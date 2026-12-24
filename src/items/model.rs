use serde_json::Value;
use std::collections::HashMap;

use super::packs::{split, Assets};

pub const GRASS: u32 = 0x91bd59;
pub const FOLIAGE: u32 = 0x48b518;
const LEATHER: u32 = 0xa06540;
const WATER: u32 = 0x385dc6;
const MAX_DEPTH: usize = 24;
const FLAT: [&str; 5] = ["builtin/generated", "item/generated", "item/handheld", "item/handheld_rod", "item/handheld_mace"];

pub struct Layer {
    pub texture: String,
    pub tint: Option<u32>,
}

pub struct Face {
    pub texture: String,
    pub uv: Option<[f32; 4]>,
    pub tint: Option<u32>,
}

pub struct Element {
    pub from: [f32; 3],
    pub to: [f32; 3],
    pub up: Option<Face>,
    pub north: Option<Face>,
    pub east: Option<Face>,
}

pub enum Look {
    Flat(Vec<Layer>),
    Block(Vec<Element>),
}

fn colour(v: &Value) -> Option<u32> {
    if let Some(n) = v.as_i64() {
        return Some(n as u32 & 0xff_ffff);
    }
    let rgb = v.as_array().filter(|a| a.len() == 3)?;
    let part = |i: usize| (rgb[i].as_f64().unwrap_or(0.0).clamp(0.0, 1.0) * 255.0).round() as u32;
    Some(part(0) << 16 | part(1) << 8 | part(2))
}

fn tint(v: &Value) -> Option<u32> {
    match v.get("type")?.as_str()?.trim_start_matches("minecraft:") {
        "constant" => colour(v.get("value")?),
        "grass" => Some(GRASS),
        _ => colour(v.get("default")?),
    }
}

fn pick(v: &Value, tints: &mut Vec<Option<u32>>) -> Option<String> {
    let kind = v.get("type")?.as_str()?.trim_start_matches("minecraft:");
    let first = |list: Option<&Value>, key: Option<&str>, tints: &mut Vec<Option<u32>>| {
        list?.as_array()?.iter().find_map(|e| pick(key.map_or(Some(e), |k| e.get(k))?, tints))
    };
    match kind {
        "model" => {
            *tints = v.get("tints").and_then(Value::as_array).map(|a| a.iter().map(tint).collect()).unwrap_or_default();
            v.get("model")?.as_str().map(String::from)
        }
        "condition" => v.get("on_false").and_then(|m| pick(m, tints)).or_else(|| pick(v.get("on_true")?, tints)),
        "select" if v.get("property").and_then(Value::as_str).is_some_and(|p| p.trim_start_matches("minecraft:") == "display_context") => {
            let gui = |c: &&Value| c.get("when").is_some_and(|w| w.as_str() == Some("gui") || w.as_array().is_some_and(|a| a.iter().any(|x| x.as_str() == Some("gui"))));
            let case = v.get("cases").and_then(Value::as_array).and_then(|cases| cases.iter().find(gui));
            case.and_then(|c| pick(c.get("model")?, tints)).or_else(|| pick(v.get("fallback")?, tints))
        }
        "select" | "range_dispatch" => v
            .get("fallback")
            .and_then(|m| pick(m, tints))
            .or_else(|| first(v.get("cases").or_else(|| v.get("entries")), Some("model"), tints)),
        "composite" => first(v.get("models"), None, tints),
        "special" => v.get("base")?.as_str().map(String::from),
        _ => None,
    }
}

struct Chain {
    textures: HashMap<String, String>,
    elements: Option<Value>,
    flat: bool,
}

fn chain(assets: &Assets, name: &str) -> Option<Chain> {
    let mut found = Chain { textures: HashMap::new(), elements: None, flat: false };
    let mut next = name.to_string();
    for _ in 0..MAX_DEPTH {
        let (ns, path) = split(&next);
        if ns == "minecraft" && FLAT.contains(&path) && found.elements.is_none() {
            found.flat = true;
            return Some(found);
        }
        let model = assets.json(ns, &format!("models/{path}.json"))?;
        if let Some(textures) = model.get("textures").and_then(Value::as_object) {
            for (key, value) in textures {
                if let Some(text) = value.as_str() {
                    found.textures.entry(key.clone()).or_insert_with(|| text.to_string());
                }
            }
        }
        if found.elements.is_none() {
            found.elements = model.get("elements").cloned();
        }
        match model.get("parent").and_then(Value::as_str) {
            Some(parent) => next = parent.to_string(),
            None => return Some(found),
        }
    }
    None
}

fn resolve<'a>(textures: &'a HashMap<String, String>, mut name: &'a str) -> Option<String> {
    for _ in 0..MAX_DEPTH {
        match name.strip_prefix('#') {
            Some(key) => name = textures.get(key)?,
            None => return Some(name.to_string()),
        }
    }
    None
}

fn guess_tint(item: &str) -> u32 {
    if ["leaves", "vine", "lily_pad"].iter().any(|w| item.contains(w)) {
        FOLIAGE
    } else {
        GRASS
    }
}

fn numbers<const N: usize>(v: Option<&Value>) -> Option<[f32; N]> {
    let list = v?.as_array().filter(|a| a.len() == N)?;
    let mut out = [0.0; N];
    for (slot, value) in out.iter_mut().zip(list) {
        *slot = value.as_f64()? as f32;
    }
    Some(out)
}

fn face(v: Option<&Value>, textures: &HashMap<String, String>, tints: &[Option<u32>], item: &str) -> Option<Face> {
    let v = v?;
    let texture = resolve(textures, v.get("texture")?.as_str()?)?;
    let tint = v.get("tintindex").and_then(Value::as_i64).map(|i| tints.get(i as usize).copied().flatten().unwrap_or_else(|| guess_tint(item)));
    Some(Face { texture, uv: numbers(v.get("uv")), tint })
}

fn old_tint(ns: &str, item: &str) -> Option<u32> {
    match ns {
        "minecraft" if item.starts_with("leather_") => Some(LEATHER),
        "minecraft" if item.ends_with("potion") => Some(WATER),
        _ => None,
    }
}

pub fn look(assets: &Assets, ns: &str, item: &str) -> Option<Look> {
    let mut tints = Vec::new();
    let model = match assets.json(ns, &format!("items/{item}.json")) {
        Some(definition) => pick(definition.get("model")?, &mut tints)?,
        None => {
            tints = old_tint(ns, item).into_iter().map(Some).collect();
            format!("{ns}:item/{item}")
        }
    };
    let found = chain(assets, &model)?;
    if found.flat {
        let layers: Vec<Layer> = (0..)
            .map_while(|i| found.textures.get(&format!("layer{i}")).map(|t| (i, t)))
            .filter_map(|(i, t)| Some(Layer { texture: resolve(&found.textures, t)?, tint: tints.get(i).copied().flatten() }))
            .collect();
        return (!layers.is_empty()).then_some(Look::Flat(layers));
    }
    let elements: Vec<Element> = found
        .elements?
        .as_array()?
        .iter()
        .filter_map(|e| {
            let faces = e.get("faces")?;
            let side = |key: &str| face(faces.get(key), &found.textures, &tints, item);
            Some(Element { from: numbers(e.get("from"))?, to: numbers(e.get("to"))?, up: side("up"), north: side("north"), east: side("east") })
        })
        .collect();
    (!elements.is_empty()).then_some(Look::Block(elements))
}
