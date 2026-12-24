use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

pub const FIELD: &str = "__proof";
pub const MAX_SKEW_MS: u64 = 5 * 60 * 1000;
const LABEL: &str = "mineshire-reeve-1";
const CODE_LETTERS: &[u8; 32] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Proof {
    pub key: String,
    pub name: String,
    pub at: u64,
    pub nonce: String,
    pub sig: String,
}

pub fn canonical(value: &Value) -> String {
    let mut out = String::new();
    write(value, &mut out);
    out
}

fn write(value: &Value, out: &mut String) {
    match value {
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
            out.push('{');
            for (n, key) in keys.into_iter().enumerate() {
                if n > 0 {
                    out.push(',');
                }
                out.push_str(&serde_json::to_string(key).unwrap_or_default());
                out.push(':');
                write(&map[key], out);
            }
            out.push('}');
        }
        Value::Array(items) => {
            out.push('[');
            for (n, item) in items.iter().enumerate() {
                if n > 0 {
                    out.push(',');
                }
                write(item, out);
            }
            out.push(']');
        }
        Value::Number(number) => match (number.as_i64(), number.as_u64(), number.as_f64()) {
            (Some(i), _, _) => out.push_str(&i.to_string()),
            (_, Some(u), _) => out.push_str(&u.to_string()),
            (_, _, Some(f)) if f.fract() == 0.0 && f.abs() < 1e21 => out.push_str(&format!("{f:.0}")),
            (_, _, Some(f)) => out.push_str(&f.to_string()),
            _ => out.push_str("null"),
        },
        other => out.push_str(&other.to_string()),
    }
}

pub fn digest(args: &Value) -> String {
    hex(&Sha256::digest(canonical(args).as_bytes()))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn message(device: &str, command: &str, at: u64, nonce: &str, digest: &str) -> String {
    format!("{LABEL}\n{device}\n{command}\n{at}\n{nonce}\n{digest}")
}

pub fn public_key(secret: &[u8; 32]) -> String {
    STANDARD.encode(SigningKey::from_bytes(secret).verifying_key().to_bytes())
}

pub fn sign(secret: &[u8; 32], name: &str, device: &str, command: &str, digest: &str, at: u64, nonce: &str) -> Proof {
    let key = SigningKey::from_bytes(secret);
    let sig = key.sign(message(device, command, at, nonce, digest).as_bytes());
    Proof {
        key: STANDARD.encode(key.verifying_key().to_bytes()),
        name: name.chars().take(64).collect(),
        at,
        nonce: nonce.to_string(),
        sig: STANDARD.encode(sig.to_bytes()),
    }
}

pub fn verify(proof: &Proof, device: &str, command: &str, digest: &str) -> bool {
    let key: Option<[u8; 32]> = STANDARD.decode(&proof.key).ok().and_then(|b| b.try_into().ok());
    let sig: Option<[u8; 64]> = STANDARD.decode(&proof.sig).ok().and_then(|b| b.try_into().ok());
    let (Some(key), Some(sig)) = (key, sig) else { return false };
    let Ok(key) = VerifyingKey::from_bytes(&key) else { return false };
    let valid_nonce = (8..=64).contains(&proof.nonce.len()) && proof.nonce.bytes().all(|b| b.is_ascii_alphanumeric());
    valid_nonce && key.verify(message(device, command, proof.at, &proof.nonce, digest).as_bytes(), &Signature::from_bytes(&sig)).is_ok()
}

pub fn code(key: &str) -> String {
    let hash = Sha256::digest(key.as_bytes());
    let mut bits: u64 = 0;
    for byte in &hash[..5] {
        bits = (bits << 8) | u64::from(*byte);
    }
    let letters: String = (0..8).rev().map(|n| CODE_LETTERS[((bits >> (n * 5)) & 31) as usize] as char).collect();
    format!("{}-{}", &letters[..4], &letters[4..])
}

pub fn take(args: &mut Value) -> Option<Proof> {
    let raw = args.as_object_mut()?.remove(FIELD)?;
    serde_json::from_value(raw).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const SECRET: [u8; 32] = [7; 32];

    #[test]
    fn canonical_text_sorts_keys_and_matches_what_the_app_writes() {
        let args = json!({ "path": "plugins/a.jar", "id": "paper-ab12", "nested": { "z": 1, "a": [true, null, 4.5, -3] }, "text": "line\n\"quoted\"\u{1}ş" });
        assert_eq!(canonical(&args), r#"{"id":"paper-ab12","nested":{"a":[true,null,4.5,-3],"z":1},"path":"plugins/a.jar","text":"line\n\"quoted\"\u0001ş"}"#);
    }

    #[test]
    fn the_shared_test_vector_gives_the_same_digest_as_the_app() {
        let args = json!({ "id": "paper-ab12", "patch": { "jvmArgs": ["-XX:+UseG1GC"], "memoryGb": 4.5 } });
        assert_eq!(digest(&args), "e1d168c138a649012c96e7fd8b9fa67e37a87e1008d4d27f9f81f94053e05168");
    }

    #[test]
    fn a_signed_request_verifies_only_for_its_own_device_command_and_arguments() {
        let args = json!({ "id": "paper-ab12" });
        let proof = sign(&SECRET, "Desk", "dev-1", "start_server", &digest(&args), 1000, "abcdefgh12");
        assert!(verify(&proof, "dev-1", "start_server", &digest(&args)));
        assert!(!verify(&proof, "dev-2", "start_server", &digest(&args)));
        assert!(!verify(&proof, "dev-1", "delete_server", &digest(&args)));
        assert!(!verify(&proof, "dev-1", "start_server", &digest(&json!({ "id": "other" }))));
        let mut later = proof.clone();
        later.at = 2000;
        assert!(!verify(&later, "dev-1", "start_server", &digest(&args)));
    }

    #[test]
    fn a_proof_with_a_strange_nonce_is_refused() {
        let args = json!({});
        let proof = sign(&SECRET, "Desk", "d", "c", &digest(&args), 1, "a b");
        assert!(!verify(&proof, "d", "c", &digest(&args)));
    }

    #[test]
    fn the_proof_is_taken_out_of_the_arguments() {
        let proof = sign(&SECRET, "Desk", "d", "c", &digest(&json!({ "id": "x" })), 1, "abcdefgh");
        let mut args = json!({ "id": "x", FIELD: proof });
        assert_eq!(take(&mut args), Some(proof));
        assert_eq!(args, json!({ "id": "x" }));
    }

    #[test]
    fn codes_are_short_and_stable() {
        let key = public_key(&SECRET);
        assert_eq!(code(&key), code(&key));
        assert_eq!(code(&key).len(), 9);
        assert_ne!(code(&key), code(&public_key(&[8; 32])));
    }
}
