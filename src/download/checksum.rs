use sha1::{Digest, Sha1};
use sha2::Sha256;

#[derive(Clone, Debug, PartialEq)]
pub enum Checksum {
    Sha1(String),
    Sha256(String),
}

impl Checksum {
    pub fn parse(text: &str) -> Option<Self> {
        let (kind, hex) = match text.trim().split_once(':') {
            Some((kind, hex)) => (kind.to_ascii_lowercase(), hex),
            None => (String::new(), text.trim()),
        };
        if hex.is_empty() || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
            return None;
        }
        let hex = hex.to_ascii_lowercase();
        match (kind.as_str(), hex.len()) {
            ("sha1" | "", 40) => Some(Self::Sha1(hex)),
            ("sha256" | "", 64) => Some(Self::Sha256(hex)),
            _ => None,
        }
    }

    pub fn from_options(sha1: Option<&str>, sha256: Option<&str>) -> Result<Option<Self>, String> {
        let bad = || "A download came with a checksum that isn’t valid, so it was not fetched.".to_string();
        match (sha256, sha1) {
            (Some(text), _) => Self::parse(text).filter(|c| matches!(c, Self::Sha256(_))).map(Some).ok_or_else(bad),
            (None, Some(text)) => Self::parse(text).filter(|c| matches!(c, Self::Sha1(_))).map(Some).ok_or_else(bad),
            (None, None) => Ok(None),
        }
    }

    pub fn hasher(&self) -> Hasher {
        match self {
            Self::Sha1(_) => Hasher::Sha1(Sha1::new()),
            Self::Sha256(_) => Hasher::Sha256(Sha256::new()),
        }
    }

    fn expected(&self) -> &str {
        match self {
            Self::Sha1(hex) | Self::Sha256(hex) => hex,
        }
    }
}

pub enum Hasher {
    Sha1(Sha1),
    Sha256(Sha256),
}

impl Hasher {
    pub fn update(&mut self, bytes: &[u8]) {
        match self {
            Self::Sha1(h) => h.update(bytes),
            Self::Sha256(h) => h.update(bytes),
        }
    }

    pub fn matches(self, want: &Checksum) -> bool {
        let got = match self {
            Self::Sha1(h) => format!("{:x}", h.finalize()),
            Self::Sha256(h) => format!("{:x}", h.finalize()),
        };
        got == want.expected()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_github_and_bare_forms() {
        assert_eq!(Checksum::parse(&format!("sha256:{}", "A".repeat(64))), Some(Checksum::Sha256("a".repeat(64))));
        assert_eq!(Checksum::parse(&"b".repeat(40)), Some(Checksum::Sha1("b".repeat(40))));
        assert_eq!(Checksum::parse("sha256:abc"), None);
        assert_eq!(Checksum::parse("md5:d41d8cd98f00b204e9800998ecf8427e"), None);
        assert_eq!(Checksum::parse("zz"), None);
    }

    #[test]
    fn a_wrong_kind_for_the_field_is_refused() {
        assert!(Checksum::from_options(Some(&"a".repeat(64)), None).is_err());
        assert!(Checksum::from_options(None, Some(&"a".repeat(40))).is_err());
        assert_eq!(Checksum::from_options(None, None), Ok(None));
    }

    #[test]
    fn matches_known_digests() {
        let mut h = Checksum::Sha256(String::new()).hasher();
        h.update(b"abc");
        assert!(h.matches(&Checksum::Sha256("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad".into())));
        let mut h = Checksum::Sha1(String::new()).hasher();
        h.update(b"abc");
        assert!(h.matches(&Checksum::Sha1("a9993e364706816aba3e25717850c26c9cd0d89d".into())));
    }
}
