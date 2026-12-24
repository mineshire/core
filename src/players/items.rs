use serde::Serialize;

use crate::nbt::Tag;

#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Item {
    pub slot: i32,
    pub id: String,
    pub count: i32,
    pub enchantments: Vec<Enchantment>,
    pub glint: bool,
    pub name: Option<String>,
    pub damage: Option<i64>,
    pub max_damage: Option<i64>,
    pub contents: Vec<Item>,
}

#[derive(Serialize, Debug, PartialEq)]
pub struct Enchantment {
    pub id: String,
    pub level: i64,
}

const MAX_NESTING: usize = 2;

pub fn item_of(entry: &Tag, slot: Option<i32>) -> Option<Item> {
    read(entry, slot, 0)
}

fn read(entry: &Tag, slot: Option<i32>, depth: usize) -> Option<Item> {
    let id = entry.get("id")?.text()?.to_string();
    let count = entry.get("count").or_else(|| entry.get("Count")).and_then(Tag::int).unwrap_or(1) as i32;
    let slot = slot.unwrap_or_else(|| entry.get("Slot").and_then(Tag::int).unwrap_or(0) as i32);
    let components = entry.get("components");
    let old = entry.get("tag");
    let part = |new: &str| components.and_then(|c| c.get(new));
    let legacy = |key: &str| old.and_then(|t| t.get(key));

    let mut enchantments = levels(part("minecraft:enchantments").or_else(|| legacy("Enchantments")));
    enchantments.extend(levels(part("minecraft:stored_enchantments").or_else(|| legacy("StoredEnchantments"))));
    let glint = match part("minecraft:enchantment_glint_override").and_then(Tag::int) {
        Some(on) => on != 0,
        None => !enchantments.is_empty(),
    };
    let name = part("minecraft:custom_name")
        .or_else(|| legacy("display").and_then(|d| d.get("Name")))
        .and_then(text_of)
        .filter(|n| !n.trim().is_empty());
    let damage = part("minecraft:damage").or_else(|| legacy("Damage")).and_then(Tag::int).filter(|d| *d > 0);
    let max_damage = part("minecraft:max_damage").and_then(Tag::int);
    let contents = if depth < MAX_NESTING { contents_of(components, old, depth + 1) } else { Vec::new() };

    Some(Item { slot, id, count, enchantments, glint, name, damage, max_damage, contents })
}

fn contents_of(components: Option<&Tag>, old: Option<&Tag>, depth: usize) -> Vec<Item> {
    if let Some(container) = components.and_then(|c| c.get("minecraft:container")) {
        return list(Some(container))
            .iter()
            .filter_map(|e| read(e.get("item")?, Some(e.get("slot").and_then(Tag::int).unwrap_or(0) as i32), depth))
            .collect();
    }
    if let Some(bundle) = components.and_then(|c| c.get("minecraft:bundle_contents")) {
        return list(Some(bundle)).iter().enumerate().filter_map(|(i, e)| read(e, Some(i as i32), depth)).collect();
    }
    let legacy = old.and_then(|t| t.get("BlockEntityTag")).and_then(|b| b.get("Items")).or_else(|| old.and_then(|t| t.get("Items")));
    list(legacy).iter().filter_map(|e| read(e, None, depth)).collect()
}

fn list(tag: Option<&Tag>) -> &[Tag] {
    tag.and_then(Tag::list).unwrap_or_default()
}

fn levels(tag: Option<&Tag>) -> Vec<Enchantment> {
    let Some(tag) = tag else { return Vec::new() };
    if let Some(list) = tag.list() {
        return list
            .iter()
            .filter_map(|e| Some(Enchantment { id: e.get("id")?.text()?.to_string(), level: e.get("lvl")?.int()? }))
            .collect();
    }
    let Tag::Compound(map) = tag.get("levels").unwrap_or(tag) else { return Vec::new() };
    let mut found: Vec<Enchantment> =
        map.iter().filter_map(|(id, level)| Some(Enchantment { id: id.clone(), level: level.int()? })).collect();
    found.sort_by(|a, b| a.id.cmp(&b.id));
    found
}

pub fn text_of(tag: &Tag) -> Option<String> {
    match tag {
        Tag::Text(s) => match serde_json::from_str::<serde_json::Value>(s) {
            Ok(value) if s.trim_start().starts_with(['{', '[', '"']) => Some(json_text(&value)),
            _ => Some(s.clone()),
        },
        Tag::Compound(_) => {
            let mut out = tag.get("text").and_then(Tag::text).unwrap_or_default().to_string();
            for part in tag.get("extra").and_then(Tag::list).unwrap_or_default() {
                out.push_str(&text_of(part).unwrap_or_default());
            }
            Some(out)
        }
        Tag::List(parts) => Some(parts.iter().filter_map(text_of).collect()),
        _ => None,
    }
}

fn json_text(value: &serde_json::Value) -> String {
    match value {
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Array(parts) => parts.iter().map(json_text).collect(),
        serde_json::Value::Object(map) => {
            let mut out = map.get("text").and_then(|t| t.as_str()).unwrap_or_default().to_string();
            for part in map.get("extra").and_then(|e| e.as_array()).into_iter().flatten() {
                out.push_str(&json_text(part));
            }
            out
        }
        _ => String::new(),
    }
}

pub fn items(list: Option<&Tag>) -> Vec<Item> {
    list.and_then(Tag::list).unwrap_or_default().iter().filter_map(|entry| item_of(entry, None)).collect()
}

pub fn worn(root: &Tag) -> Vec<Item> {
    [("feet", 100), ("legs", 101), ("chest", 102), ("head", 103), ("offhand", -106)]
        .iter()
        .filter_map(|(key, slot)| item_of(root.get("equipment")?.get(key)?, Some(*slot)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn compound(pairs: Vec<(&str, Tag)>) -> Tag {
        Tag::Compound(pairs.into_iter().map(|(k, v)| (k.to_string(), v)).collect::<HashMap<_, _>>())
    }

    fn stack(id: &str, components: Tag) -> Tag {
        compound(vec![("id", Tag::Text(id.into())), ("count", Tag::Int(1)), ("Slot", Tag::Byte(0)), ("components", components)])
    }

    fn mace(components: Tag) -> Tag {
        stack("minecraft:mace", components)
    }

    #[test]
    fn reads_enchantments_written_by_new_versions() {
        let entry = mace(compound(vec![(
            "minecraft:enchantments",
            compound(vec![("minecraft:wind_burst", Tag::Int(3)), ("minecraft:mending", Tag::Int(1))]),
        )]));
        let item = item_of(&entry, None).unwrap();
        assert!(item.glint);
        assert_eq!(item.enchantments, vec![
            Enchantment { id: "minecraft:mending".into(), level: 1 },
            Enchantment { id: "minecraft:wind_burst".into(), level: 3 },
        ]);
    }

    #[test]
    fn reads_enchantments_with_a_levels_wrapper_and_a_glint_override() {
        let entry = mace(compound(vec![
            ("minecraft:enchantments", compound(vec![("levels", compound(vec![("minecraft:unbreaking", Tag::Int(3))]))])),
            ("minecraft:enchantment_glint_override", Tag::Byte(0)),
        ]));
        let item = item_of(&entry, None).unwrap();
        assert!(!item.glint);
        assert_eq!(item.enchantments, vec![Enchantment { id: "minecraft:unbreaking".into(), level: 3 }]);
    }

    #[test]
    fn reads_enchantments_of_old_saves_and_books() {
        let entry = compound(vec![
            ("id", Tag::Text("minecraft:enchanted_book".into())),
            ("Count", Tag::Byte(1)),
            ("tag", compound(vec![(
                "StoredEnchantments",
                Tag::List(vec![compound(vec![("id", Tag::Text("minecraft:sharpness".into())), ("lvl", Tag::Short(5))])]),
            )])),
        ]);
        let item = item_of(&entry, None).unwrap();
        assert!(item.glint);
        assert_eq!(item.enchantments, vec![Enchantment { id: "minecraft:sharpness".into(), level: 5 }]);
    }

    #[test]
    fn plain_items_have_no_glint() {
        let item = item_of(&mace(compound(vec![])), None).unwrap();
        assert!(!item.glint && item.enchantments.is_empty() && item.name.is_none() && item.damage.is_none());
    }

    #[test]
    fn reads_names_in_every_format() {
        let plain = mace(compound(vec![("minecraft:custom_name", Tag::Text("Bonk".into()))]));
        assert_eq!(item_of(&plain, None).unwrap().name.as_deref(), Some("Bonk"));
        let json = mace(compound(vec![("minecraft:custom_name", Tag::Text(r#"{"text":"Bo","extra":[{"text":"nk"}]}"#.into()))]));
        assert_eq!(item_of(&json, None).unwrap().name.as_deref(), Some("Bonk"));
        let nbt = mace(compound(vec![(
            "minecraft:custom_name",
            compound(vec![("text", Tag::Text("Bo".into())), ("extra", Tag::List(vec![Tag::Text("nk".into())]))]),
        )]));
        assert_eq!(item_of(&nbt, None).unwrap().name.as_deref(), Some("Bonk"));
    }

    #[test]
    fn reads_wear() {
        let worn = mace(compound(vec![("minecraft:damage", Tag::Int(120)), ("minecraft:max_damage", Tag::Int(900))]));
        let item = item_of(&worn, None).unwrap();
        assert_eq!((item.damage, item.max_damage), (Some(120), Some(900)));
    }

    #[test]
    fn reads_what_a_shulker_box_holds() {
        let inner = compound(vec![("id", Tag::Text("minecraft:diamond".into())), ("count", Tag::Int(64))]);
        let entry = stack(
            "minecraft:shulker_box",
            compound(vec![("minecraft:container", Tag::List(vec![compound(vec![("slot", Tag::Int(4)), ("item", inner)])]))]),
        );
        let item = item_of(&entry, None).unwrap();
        assert_eq!(item.contents.len(), 1);
        assert_eq!((item.contents[0].slot, item.contents[0].id.as_str(), item.contents[0].count), (4, "minecraft:diamond", 64));
    }
}
