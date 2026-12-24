use std::collections::HashMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use super::draw::{decode, encode, render, Image};
use super::model::look;
use super::packs::{mods, Assets, Pack};
use super::parse;

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("mineshire-items-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn put(root: &Path, name: &str, bytes: &[u8]) {
    let path = root.join(name);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, bytes).unwrap();
}

fn texture(w: usize, h: usize, c: [u8; 4]) -> Vec<u8> {
    encode(&Image { w, h, px: c.repeat(w * h) }).unwrap()
}

fn vanilla(root: &Path) -> Assets {
    Assets { vanilla: Some(Pack::Dir(root.to_path_buf())), mods: HashMap::new() }
}

#[test]
fn a_flat_item_uses_its_layers_in_order() {
    let root = scratch("flat");
    put(&root, "assets/minecraft/models/item/stick.json", br#"{"parent":"minecraft:item/handheld","textures":{"layer0":"minecraft:item/stick"}}"#);
    put(&root, "assets/minecraft/textures/item/stick.png", &texture(16, 16, [200, 100, 50, 255]));
    let assets = vanilla(&root);
    let image = render(&assets, &look(&assets, "minecraft", "stick").unwrap()).unwrap();
    assert_eq!((image.w, image.h), (16, 16));
    assert_eq!(&image.px[0..4], &[200, 100, 50, 255]);
}

#[test]
fn an_item_definition_picks_its_model_and_tint() {
    let root = scratch("definition");
    put(
        &root,
        "assets/minecraft/items/potion.json",
        br#"{"model":{"type":"minecraft:model","model":"minecraft:item/potion","tints":[{"type":"minecraft:potion","default":-13083194}]}}"#,
    );
    put(&root, "assets/minecraft/models/item/potion.json", br#"{"parent":"item/generated","textures":{"layer0":"item/potion"}}"#);
    put(&root, "assets/minecraft/textures/item/potion.png", &texture(16, 16, [255, 255, 255, 255]));
    let assets = vanilla(&root);
    let image = render(&assets, &look(&assets, "minecraft", "potion").unwrap()).unwrap();
    let want = (-13083194i64 as u32) & 0xff_ffff;
    assert_eq!(&image.px[0..3], &[(want >> 16) as u8, (want >> 8) as u8, want as u8]);
}

#[test]
fn the_inventory_look_wins_over_the_held_one() {
    let root = scratch("display");
    put(
        &root,
        "assets/minecraft/items/iron_spear.json",
        br#"{"model":{"type":"minecraft:select","property":"minecraft:display_context","cases":[{"when":["gui","ground"],"model":{"type":"minecraft:model","model":"minecraft:item/iron_spear"}}],"fallback":{"type":"minecraft:model","model":"minecraft:item/iron_spear_in_hand"}}}"#,
    );
    put(&root, "assets/minecraft/models/item/iron_spear.json", br#"{"parent":"item/generated","textures":{"layer0":"item/iron_spear"}}"#);
    put(&root, "assets/minecraft/models/item/iron_spear_in_hand.json", br#"{"parent":"item/generated","textures":{"layer0":"item/iron_spear_in_hand"}}"#);
    put(&root, "assets/minecraft/textures/item/iron_spear.png", &texture(16, 16, [1, 2, 3, 255]));
    put(&root, "assets/minecraft/textures/item/iron_spear_in_hand.png", &texture(32, 32, [9, 9, 9, 255]));
    let assets = vanilla(&root);
    let image = render(&assets, &look(&assets, "minecraft", "iron_spear").unwrap()).unwrap();
    assert_eq!((image.w, &image.px[0..4]), (16, &[1, 2, 3, 255][..]));
}

#[test]
fn a_block_is_drawn_as_a_shaded_cube() {
    let root = scratch("block");
    put(
        &root,
        "assets/minecraft/models/block/cube_all.json",
        br##"{"textures":{"particle":"#all"},"elements":[{"from":[0,0,0],"to":[16,16,16],"faces":{"up":{"texture":"#all"},"north":{"texture":"#all"},"east":{"texture":"#all"},"south":{"texture":"#all"}}}]}"##,
    );
    put(&root, "assets/minecraft/models/block/stone.json", br#"{"parent":"block/cube_all","textures":{"all":"block/stone"}}"#);
    put(&root, "assets/minecraft/models/item/stone.json", br#"{"parent":"minecraft:block/stone"}"#);
    put(&root, "assets/minecraft/textures/block/stone.png", &texture(16, 16, [100, 100, 100, 255]));
    let assets = vanilla(&root);
    let image = render(&assets, &look(&assets, "minecraft", "stone").unwrap()).unwrap();
    assert_eq!((image.w, image.h), (64, 64));
    let pixel = |x: usize, y: usize| &image.px[(y * 64 + x) * 4..(y * 64 + x) * 4 + 4];
    assert_eq!(pixel(32, 12), &[100, 100, 100, 255]);
    assert_eq!(pixel(16, 40), &[80, 80, 80, 255]);
    assert_eq!(pixel(48, 40), &[60, 60, 60, 255]);
    assert_eq!(pixel(1, 1)[3], 0);
}

#[test]
fn a_mod_item_is_read_from_its_jar() {
    let root = scratch("mods");
    let jar = root.join("mods").join("frost-1.0.jar");
    fs::create_dir_all(jar.parent().unwrap()).unwrap();
    let mut zip = zip::ZipWriter::new(fs::File::create(&jar).unwrap());
    let options = zip::write::SimpleFileOptions::default();
    zip.start_file("assets/frost/models/item/ice_ball.json", options).unwrap();
    zip.write_all(br#"{"parent":"minecraft:item/generated","textures":{"layer0":"frost:item/ice_ball"}}"#).unwrap();
    zip.start_file("assets/frost/textures/item/ice_ball.png", options).unwrap();
    zip.write_all(&texture(32, 32, [150, 220, 255, 255])).unwrap();
    zip.finish().unwrap();
    let assets = Assets { vanilla: None, mods: mods(&root.join("mods")) };
    let image = render(&assets, &look(&assets, "frost", "ice_ball").unwrap()).unwrap();
    assert_eq!((image.w, image.h), (32, 32));
    assert_eq!(&image.px[0..4], &[150, 220, 255, 255]);
}

#[test]
fn an_animated_texture_shows_its_first_frame() {
    let mut px = [10u8, 20, 30, 255].repeat(16 * 16);
    px.extend([90u8, 90, 90, 255].repeat(16 * 16));
    let image = decode(&encode(&Image { w: 16, h: 32, px }).unwrap()).unwrap();
    assert_eq!((image.w, image.h), (16, 16));
    assert!(image.px.chunks(4).all(|c| c == [10, 20, 30, 255]));
}

#[test]
fn an_unknown_or_unsafe_item_gives_nothing() {
    let root = scratch("unknown");
    let assets = vanilla(&root);
    assert!(look(&assets, "minecraft", "chest").is_none());
    assert!(parse("minecraft:../../secret").is_none());
    assert!(parse("Minecraft:Stone").is_none());
    assert!(parse("a/b:stone").is_none());
    assert_eq!(parse("stone"), Some(("minecraft".into(), "stone".into())));
}

#[test]
fn only_item_pictures_are_unpacked_from_the_game_file() {
    let root = scratch("extract");
    let jar = root.join("client.jar");
    let mut zip = zip::ZipWriter::new(fs::File::create(&jar).unwrap());
    let options = zip::write::SimpleFileOptions::default();
    for name in ["assets/minecraft/textures/item/apple.png", "assets/minecraft/models/item/apple.json", "assets/minecraft/sounds.json", "net/minecraft/Main.class"] {
        zip.start_file(name, options).unwrap();
        zip.write_all(b"x").unwrap();
    }
    zip.finish().unwrap();
    let into = root.join("1.21.4.zip");
    super::vanilla::extract(&jar, &into).unwrap();
    let kept = Pack::Zip(into);
    assert_eq!(kept.read("assets/minecraft/textures/item/apple.png").as_deref(), Some(&b"x"[..]));
    assert!(kept.read("assets/minecraft/models/item/apple.json").is_some());
    assert!(kept.read("assets/minecraft/sounds.json").is_none());
    assert!(kept.read("net/minecraft/Main.class").is_none());
}

#[test]
fn a_version_no_server_uses_any_more_is_removed() {
    let root = scratch("prune");
    for name in ["26.4.zip", "1.21.4.zip", "1.20.1.zip"] {
        put(&root, name, b"x");
    }
    super::vanilla::prune_in(&root, &["26.4".to_string(), "1.20.1".to_string(), "26.4".to_string()]);
    assert!(root.join("26.4.zip").is_file());
    assert!(root.join("1.20.1.zip").is_file());
    assert!(!root.join("1.21.4.zip").exists());
}
