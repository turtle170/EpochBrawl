//! Player characters. A character is a folder:
//! `character.json` (stats and moves), `sprite.png`, optional `.luau` scripts named by moves, and
//! optionally `brain.brain`. Folders may come from strangers, so everything is checked.

use std::path::{Path, PathBuf};

use crate::fighter::{roster, v1_slots, FighterDef};
use crate::ppo::Net;
use crate::script;
use crate::train::{decode_brain, slug};
use crate::view::{decode_png, CELL, COLUMNS};

pub const MAX_CHARACTERS: usize = 24;
const MAX_MANIFEST: u64 = 64 * 1024;
const MAX_SPRITE: u64 = 1024 * 1024;
const MAX_BRAIN: u64 = 1024 * 1024;
const MAX_IMAGE_SIDE: u32 = 1024;

pub struct Character {
    pub def: FighterDef,
    /// One atlas row: 8 cells of 32x32 RGBA.
    pub row: Vec<u8>,
    pub brain: Option<(Net, u64)>,
    /// The files that make it up, as read, for keeping a copy.
    files: Vec<(String, Vec<u8>)>,
}

/// Read a regular file of a sensible size. Links are refused.
fn read(dir: &Path, name: &str, max: u64) -> Result<Vec<u8>, String> {
    let path = dir.join(name);
    let meta = std::fs::symlink_metadata(&path).map_err(|_| format!("{name} is missing"))?;
    if !meta.is_file() {
        return Err(format!("{name} is not a plain file"));
    }
    if meta.len() > max {
        return Err(format!("{name} is too large"));
    }
    std::fs::read(path).map_err(|e| format!("{name} cannot be read: {e}"))
}

/// A bare file name, so a manifest cannot point outside its folder.
fn plain_name(name: &str) -> bool {
    name.ends_with(".luau")
        && name.len() <= 64
        && !name.starts_with('.')
        && name.chars().all(|c| c.is_ascii_alphanumeric() || "._- ".contains(c))
}

/// Turn any picture into an atlas row. A strip 4 or 8 times as wide as tall is read as frames
/// (idle, step, step, attack); anything else is one still picture used for every frame.
fn sprite_row(png: &[u8]) -> Result<Vec<u8>, String> {
    let (rgba, w, h) = decode_png(png, MAX_IMAGE_SIDE)?;
    let cell = CELL as usize;
    let row_width = (COLUMNS * CELL) as usize;
    let mut row = vec![0u8; row_width * cell * 4];
    let (w, h) = (w as usize, h as usize);
    let frames = if w == h * 4 { 4 } else if w == h * 8 { 8 } else { 1 };
    let (frame_w, frame_h) = (w / frames, h);
    // Fit inside the cell, standing on its bottom edge.
    let longest = frame_w.max(frame_h);
    let (out_w, out_h) = ((frame_w * cell / longest).max(1), (frame_h * cell / longest).max(1));
    for column in 0..frames.max(4) {
        let source = if frames == 1 { 0 } else { column * frame_w };
        for y in 0..out_h {
            for x in 0..out_w {
                let (sx, sy) = (source + x * frame_w / out_w, y * frame_h / out_h);
                let at = ((cell - out_h + y) * row_width + column * cell + (cell - out_w) / 2 + x) * 4;
                row[at..at + 4].copy_from_slice(&rgba[(sy * w + sx) * 4..][..4]);
            }
        }
    }
    Ok(row)
}

pub fn load(dir: &Path) -> Result<Character, String> {
    let manifest = read(dir, "character.json", MAX_MANIFEST)?;
    let mut def: FighterDef = serde_json::from_slice(&manifest).map_err(|e| format!("character.json: {e}"))?;
    def.sanitize()?;
    if roster().iter().any(|b| b.name.eq_ignore_ascii_case(&def.name)) {
        return Err(format!("{} is a built-in fighter; pick another name", def.name));
    }
    let sprite = read(dir, "sprite.png", MAX_SPRITE)?;
    let row = sprite_row(&sprite)?;
    let mut files = vec![("character.json".to_string(), manifest), ("sprite.png".to_string(), sprite)];
    for m in def.all_moves_mut() {
        let Some(name) = m.script.take() else { continue };
        if !plain_name(&name) {
            return Err(format!("{}: \"script\" must be a .luau file name in the same folder", m.name));
        }
        let bytes = read(dir, &name, script::MAX_SOURCE as u64)?;
        let source = String::from_utf8(bytes.clone()).map_err(|_| format!("{name} is not text"))?;
        // Try it once, so mistakes show up now rather than in a fight.
        let try_out = script::Context { range: m.range, power: m.power, radius: m.radius, ..Default::default() };
        script::run(&source, &try_out).map_err(|e| format!("{name}: {e}"))?;
        m.script = Some(source);
        files.push((name, bytes));
    }
    let brain = if dir.join("brain.brain").exists() {
        let bytes = read(dir, "brain.brain", MAX_BRAIN)?;
        let brain = decode_brain(&bytes, v1_slots(&def.name)).map_err(|e| format!("brain.brain: {e}"))?;
        files.push(("brain.brain".to_string(), bytes));
        Some(brain)
    } else {
        None
    };
    Ok(Character { def, row, brain, files })
}

fn home(data: &Path, name: &str) -> PathBuf {
    data.join("characters").join(slug(name))
}

/// Keep a copy under the game's data folder, replacing an earlier version of the same character.
pub fn install(character: &Character, data: &Path) -> Result<(), String> {
    let target = home(data, &character.def.name);
    // Build beside it first, so a failed write leaves the old version in place.
    let staging = target.with_extension("new");
    let fail = |e: std::io::Error| format!("could not save the character: {e}");
    let _ = std::fs::remove_dir_all(&staging);
    std::fs::create_dir_all(&staging).map_err(fail)?;
    for (name, bytes) in &character.files {
        std::fs::write(staging.join(name), bytes).map_err(fail)?;
    }
    if target.exists() {
        std::fs::remove_dir_all(&target).map_err(fail)?;
    }
    std::fs::rename(staging, target).map_err(fail)
}

/// Delete the game's copy. The player's own folder and the trained brain stay.
pub fn uninstall(data: &Path, name: &str) -> Result<(), String> {
    std::fs::remove_dir_all(home(data, name)).map_err(|e| format!("could not remove {name}: {e}"))
}

/// Every character kept in the data folder; one that no longer loads is reported, not fatal.
pub fn installed(data: &Path) -> Vec<Result<Character, String>> {
    let Ok(entries) = std::fs::read_dir(data.join("characters")) else { return Vec::new() };
    let mut dirs: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir() && p.extension().is_none())
        .collect();
    dirs.sort();
    dirs.truncate(MAX_CHARACTERS);
    dirs.iter()
        .map(|d| load(d).map_err(|e| format!("{}: {e}", d.file_name().unwrap_or_default().to_string_lossy())))
        .collect()
}

const EXAMPLE_MANIFEST: &str = r#"{
  "name": "Spark Mage",
  "hp": 75,
  "speed": 2.9,
  "basic": { "name": "Poke", "kind": "melee", "range": 1.1, "cooldown": 0.6, "power": 6 },
  "moves": [
    { "name": "Triple spark", "kind": "projectile", "range": 8, "cooldown": 2.2, "power": 24,
      "look": "shuriken", "script": "triple_spark.luau" },
    { "name": "Shove", "kind": "burst", "range": 1.6, "radius": 1.6, "cooldown": 5, "power": 8, "stun": 0.8 }
  ],
  "special": { "name": "Storm", "kind": "projectile", "range": 8, "cooldown": 9, "power": 9, "count": 9,
    "look": "shuriken" }
}
"#;

const EXAMPLE_SCRIPT: &str = r#"-- A move script returns a function. It runs each time the fighter uses the move.
-- me, target: x, y, hp, max_hp.   move: range, power, radius, block_damage, roll (0 to 1).
return function(me, target, move)
    for _, angle in { -12, 0, 12 } do
        shoot(move.power / 3, angle)
    end
end
"#;

const EXAMPLE_README: &str = r#"# Your character

Edit these files, then press "Import character" in EpochBrawl and choose this folder.
Importing again with the same name updates the character. You own what you make here.

## character.json
- name (not a built-in name), hp 10-400, speed 0.5-7, radius 0.2-0.6, armor 0-0.5
- basic: the M1. Every third one in a row hits harder. Left out, it is a plain punch.
- moves: the skills, 1 to 4.
- special: usable when the meter is full from fighting. Left out, it is a plain burst.
- Each move: kind is melee, projectile, heal, explosion, dash, burst (hits all around),
  wall or trench. wall and trench build facing the nearest enemy within range, twice per life;
  they cannot be the basic attack and ignore power, stun, count and script.
  range 0.5-14, cooldown 0.3-20 seconds, power 0-60, radius 0-4, block_damage 0-12,
  stun 0-1.2 seconds, count 1-12 (a fan of projectiles, together at most 120 power),
  look is arrow, shot or shuriken. A burst, or a heal with a radius, reaches as far as its radius.
  Numbers outside these ranges are pulled back in.

## sprite.png
Facing right, transparent background. Pure magenta (255, 0, 255) becomes the team colour.
Four frames side by side (idle, step, step, attack), such as 128x32, or one still picture.

## Scripts (optional, Luau)
"script": "file.luau" lets a move do its own thing. Available:
hit(damage), shoot(damage, angle), explode(damage, x, y), knock(distance), dash(damage),
heal(amount) (heal moves only), and math and table.
The move's declared numbers are the limit: all the damage of one use adds up to at most power,
and nothing lands further than range. A script that fails or runs too long is switched off.

## brain.brain (optional)
A trained brain. Yours are in the "brains" folder of EpochBrawl's data folder.
"#;

/// A plain stand-in figure for the starter folder: 4 frames of 32x32.
fn example_sprite() -> Result<Vec<u8>, String> {
    let (w, h) = (128usize, 32usize);
    let mut rgba = vec![0u8; w * h * 4];
    let mut fill = |frame: usize, x: usize, y: usize, wide: usize, tall: usize, colour: [u8; 3]| {
        for yy in y..y + tall {
            for xx in x..x + wide {
                let at = (yy * w + frame * 32 + xx) * 4;
                rgba[at..at + 4].copy_from_slice(&[colour[0], colour[1], colour[2], 255]);
            }
        }
    };
    for frame in 0..4 {
        let step = [0, 2, 0, 1][frame];
        let reach = if frame == 3 { 6 } else { 2 };
        fill(frame, 12 - step, 25, 3, 6, [60, 50, 70]);
        fill(frame, 17 + step, 25, 3, 6, [60, 50, 70]);
        fill(frame, 11, 15, 10, 10, [255, 0, 255]);
        fill(frame, 12, 7, 8, 8, [236, 190, 150]);
        fill(frame, 17, 10, 2, 2, [30, 20, 30]);
        fill(frame, 20, 17, reach, 3, [236, 190, 150]);
    }
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, w as u32, h as u32);
    encoder.set_color(png::ColorType::Rgba);
    let mut writer = encoder.write_header().map_err(|e| e.to_string())?;
    writer.write_image_data(&rgba).map_err(|e| e.to_string())?;
    writer.finish().map_err(|e| e.to_string())?;
    Ok(out)
}

/// Write a starter character into a new folder inside `parent`. Never overwrites.
pub fn write_example(parent: &Path) -> Result<PathBuf, String> {
    let fail = |e: std::io::Error| format!("could not write the starter folder: {e}");
    let dir = parent.join("my-character");
    std::fs::create_dir(&dir).map_err(fail)?;
    let sprite = example_sprite()?;
    for (name, bytes) in [
        ("character.json", EXAMPLE_MANIFEST.as_bytes()),
        ("triple_spark.luau", EXAMPLE_SCRIPT.as_bytes()),
        ("README.md", EXAMPLE_README.as_bytes()),
        ("sprite.png", sprite.as_slice()),
    ] {
        std::fs::write(dir.join(name), bytes).map_err(fail)?;
    }
    Ok(dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("eb-package-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn the_starter_folder_imports_and_survives_a_restart() {
        let root = temp("example");
        let dir = write_example(&root).unwrap();
        assert!(write_example(&root).is_err(), "must not overwrite");
        let character = load(&dir).unwrap();
        assert_eq!(character.def.name, "Spark Mage");
        assert!(character.def.moves[0].script.as_ref().unwrap().contains("shoot"));
        assert_eq!(character.row.len(), 256 * 32 * 4);
        let data = root.join("data");
        install(&character, &data).unwrap();
        install(&character, &data).unwrap();
        let kept = installed(&data);
        assert_eq!(kept.len(), 1);
        assert!(kept[0].is_ok());
        // Importing the game's own copy again must not destroy it.
        let own = home(&data, "Spark Mage");
        install(&load(&own).unwrap(), &data).unwrap();
        assert!(load(&own).is_ok());
        uninstall(&data, "Spark Mage").unwrap();
        assert!(installed(&data).is_empty());
        assert!(dir.join("character.json").exists(), "the player's folder stays");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_v1_character_still_loads_and_gains_a_basic_and_a_special() {
        let root = temp("v1");
        let dir = write_example(&root).unwrap();
        let old = r#"{ "name": "Old Mage", "hp": 75, "speed": 2.9, "moves": [
            { "name": "Poke", "kind": "melee", "range": 1.1, "cooldown": 1.0, "power": 8 } ] }"#;
        std::fs::write(dir.join("character.json"), old).unwrap();
        let mut bytes = b"EBBRAIN1".to_vec();
        bytes.extend(3u64.to_le_bytes());
        bytes.extend(std::iter::repeat_n(0.0f32.to_le_bytes(), Net::v1_param_count()).flatten());
        std::fs::write(dir.join("brain.brain"), bytes).unwrap();
        let character = load(&dir).unwrap();
        assert_eq!((character.def.basic.name.as_str(), character.def.special.name.as_str()), ("Punch", "Burst"));
        assert_eq!(character.brain.unwrap().1, 3);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn bad_packages_are_refused() {
        let root = temp("bad");
        let dir = write_example(&root).unwrap();
        let manifest = dir.join("character.json");
        let with = |from: &str, to: &str| std::fs::write(&manifest, EXAMPLE_MANIFEST.replace(from, to)).unwrap();
        for (from, to) in [
            ("triple_spark.luau", "../../secret.luau"),
            ("triple_spark.luau", "/etc/passwd"),
            ("triple_spark.luau", "missing.luau"),
            ("Spark Mage", "archer"),
            ("\"hp\": 75", "\"hp\": 75, \"cheat\": 1"),
        ] {
            with(from, to);
            assert!(load(&dir).is_err(), "{to} was accepted");
        }
        with("x", "x");
        std::fs::write(dir.join("triple_spark.luau"), "return function( ").unwrap();
        assert!(load(&dir).err().unwrap().contains("triple_spark.luau"));
        std::fs::write(dir.join("triple_spark.luau"), EXAMPLE_SCRIPT).unwrap();
        std::fs::write(dir.join("sprite.png"), b"not a picture").unwrap();
        assert!(load(&dir).is_err());
        std::fs::write(dir.join("sprite.png"), vec![0; MAX_SPRITE as usize + 1]).unwrap();
        assert!(load(&dir).err().unwrap().contains("too large"));
        #[cfg(unix)]
        {
            std::fs::remove_file(dir.join("sprite.png")).unwrap();
            std::os::unix::fs::symlink("/etc/hosts", dir.join("sprite.png")).unwrap();
            assert!(load(&dir).err().unwrap().contains("plain file"));
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn any_picture_becomes_a_row() {
        let png = |w: u32, h: u32| {
            let mut out = Vec::new();
            let mut encoder = png::Encoder::new(&mut out, w, h);
            encoder.set_color(png::ColorType::Rgba);
            encoder.write_header().unwrap().write_image_data(&vec![255; (w * h * 4) as usize]).unwrap();
            out
        };
        for (w, h) in [(1, 1), (32, 32), (128, 32), (256, 32), (640, 480), (3, 900)] {
            let row = sprite_row(&png(w, h)).unwrap();
            assert_eq!(row.len(), 256 * 32 * 4);
            assert!(row.iter().any(|b| *b == 255), "{w}x{h} came out blank");
        }
        assert!(sprite_row(&png(2000, 10)).is_err());
    }
}
