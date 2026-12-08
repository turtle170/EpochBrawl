//! Turns the game into the blocks and sprites the renderer draws, and holds the sprite atlas.

use crate::fighter::Look;
use crate::game::{Game, Mode};
use crate::render::{Inst, Scene, TILT};
use crate::world::{Cell, H, LEVELS, LEVEL_HEIGHT, W};

pub const CELL: u32 = 32;
pub const COLUMNS: u32 = 8;
pub const TEAM_COLORS: [[f32; 3]; 4] = [[0.92, 0.25, 0.22], [0.25, 0.5, 0.95], [0.98, 0.76, 0.18], [0.35, 0.8, 0.35]];

/// Fighter sprite height in world units.
const SPRITE: f32 = 2.0;

/// Which way something moving over the ground points on screen: radians anticlockwise from right.
fn heading(vx: f32, vy: f32) -> f32 {
    (-vy * TILT.sin()).atan2(vx)
}

/// The sprite sheet in memory: built-in art plus rows added for player characters.
pub struct Atlas {
    pub rgba: Vec<u8>,
    pub width: u32,
    pub height: u32,
    /// Bumped when rows are added, so the renderer uploads again.
    pub version: u32,
}

/// Decode a PNG into 8-bit RGBA. `max` bounds each side, to refuse absurd images early.
pub fn decode_png(bytes: &[u8], max: u32) -> Result<(Vec<u8>, u32, u32), String> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::normalize_to_color8() | png::Transformations::ALPHA);
    let mut reader = decoder.read_info().map_err(|e| format!("not a PNG image: {e}"))?;
    let (w, h) = (reader.info().width, reader.info().height);
    if w == 0 || h == 0 || w > max || h > max {
        return Err(format!("image is {w}x{h}, the largest allowed side is {max}"));
    }
    let mut data = vec![0; reader.output_buffer_size().ok_or("image too large")?];
    let info = reader.next_frame(&mut data).map_err(|e| format!("damaged PNG: {e}"))?;
    data.truncate(info.buffer_size());
    let rgba = match info.color_type {
        png::ColorType::Rgba => data,
        png::ColorType::GrayscaleAlpha => data.chunks(2).flat_map(|p| [p[0], p[0], p[0], p[1]]).collect(),
        other => return Err(format!("unsupported colour type {other:?}")),
    };
    Ok((rgba, w, h))
}

impl Atlas {
    pub fn built_in() -> Self {
        let (rgba, width, height) = decode_png(include_bytes!("../../assets/graphics/atlas.png"), 4096)
            .expect("the built-in atlas is valid");
        Self { rgba, width, height, version: 1 }
    }

    /// Append one 8 x 1 strip of cells and return its row number.
    pub fn add_row(&mut self, rgba: &[u8]) -> Result<u32, String> {
        if rgba.len() != (self.width * CELL * 4) as usize {
            return Err("a sprite row must be 256x32".into());
        }
        let row = self.height / CELL;
        if row >= 128 {
            return Err("too many custom characters".into());
        }
        self.rgba.extend_from_slice(rgba);
        self.height += CELL;
        self.version += 1;
        Ok(row)
    }

    fn uv(&self, column: u32, row: u32) -> [f32; 4] {
        let (w, h) = (self.width as f32, self.height as f32);
        [(column * CELL) as f32 / w, (row * CELL) as f32 / h, CELL as f32 / w, CELL as f32 / h]
    }
}

fn block(pos: [f32; 3], size: [f32; 3], rgb: [f32; 3], alpha: f32) -> Inst {
    Inst { pos, size, color: [rgb[0], rgb[1], rgb[2], alpha], uv: [0.0; 4] }
}

/// A stable pseudo-random shade per tile, so surfaces are not flat.
fn grain(x: i32, y: i32, z: i32) -> f32 {
    let n = (x.wrapping_mul(73_856_093) ^ y.wrapping_mul(19_349_663) ^ z.wrapping_mul(83_492_791)) as u32;
    0.94 + (n % 13) as f32 * 0.01
}

fn tint(rgb: [f32; 3], k: f32) -> [f32; 3] {
    rgb.map(|c| (c * k).min(1.0))
}

/// Tiles whose walls or slabs would hide a fighter from the camera: per tile, the lowest level to fade.
fn faded(game: &Game) -> Vec<i32> {
    let mut from = vec![LEVELS; (W * H) as usize];
    for f in &game.sim.fighters {
        let c = f.cell();
        for dy in 0..=2 {
            for dx in -1..=1 {
                let (x, y) = (c.x + dx, c.y + dy);
                if (0..W).contains(&x) && (0..H).contains(&y) {
                    // The tile itself only fades above the fighter's head.
                    let level = if dy == 0 { c.z + 1 } else { c.z };
                    let i = (y * W + x) as usize;
                    from[i] = from[i].min(level);
                }
            }
        }
    }
    from
}

/// How far below ground level the floor of a trench lies.
pub const TRENCH_DEPTH: f32 = 0.3;

fn world(game: &Game, scene: &mut Scene) {
    let world = &game.sim.world;
    let fade = faded(game);
    for y in 0..H {
        for x in 0..W {
            let (fx, fy) = (x as f32, y as f32);
            if world.water(x, y) {
                let ripple = ((game.time * 2.0 + (x * 3 + y * 5) as f64).sin() * 0.04) as f32;
                scene.blocks.push(block([fx, fy, -0.4], [1.0, 1.0, 0.2 + ripple], tint([0.2, 0.45, 0.78], grain(x, y, 0)), 1.0));
            } else if world.trench(x, y) {
                scene.blocks.push(block([fx, fy, -0.4], [1.0, 1.0, 0.4 - TRENCH_DEPTH], tint([0.42, 0.3, 0.18], grain(x, y, 1)), 1.0));
                // Spoil heaped along the edges, so a trench reads at a glance.
                let heap = tint([0.55, 0.42, 0.26], grain(x, y, 2));
                for (dx, dy, at, size) in [
                    (0, -1, [fx, fy], [1.0, 0.16]),
                    (0, 1, [fx, fy + 0.84], [1.0, 0.16]),
                    (-1, 0, [fx, fy], [0.16, 1.0]),
                    (1, 0, [fx + 0.84, fy], [0.16, 1.0]),
                ] {
                    if !world.trench(x + dx, y + dy) {
                        scene.blocks.push(block([at[0], at[1], -TRENCH_DEPTH], [size[0], size[1], TRENCH_DEPTH + 0.08], heap, 1.0));
                    }
                }
            } else {
                let checker = if (x + y) % 2 == 0 { 1.0 } else { 0.95 };
                scene.blocks.push(block([fx, fy, -0.4], [1.0, 1.0, 0.4], tint([0.36, 0.55, 0.27], checker * grain(x, y, 1)), 1.0));
            }
            for z in 0..LEVELS {
                let c = Cell::new(x, y, z);
                let base = z as f32 * LEVEL_HEIGHT;
                let see_through = z >= fade[(y * W + x) as usize];
                let list = if see_through { &mut scene.ghosts } else { &mut scene.blocks };
                let alpha = if see_through { 0.22 } else { 1.0 };
                let slab = world.floor(c);
                if slab > 0 {
                    let wear = 0.65 + 0.35 * slab as f32 / crate::world::FLOOR_HP as f32;
                    let open_sky = (z + 1..LEVELS).all(|above| world.floor(Cell::new(x, y, above)) == 0);
                    // Roofs are tiled in courses; indoor floors are planks.
                    let (rgb, course) = if open_sky && world.wall(c) == 0 {
                        ([0.68, 0.32, 0.27], if y % 2 == 0 { 1.0 } else { 0.86 })
                    } else {
                        ([0.66, 0.45, 0.29], 1.0)
                    };
                    list.push(block([fx, fy, base - 0.14], [1.0, 1.0, 0.14], tint(rgb, wear * course * grain(x, y, z)), alpha));
                    // A raised lip along open edges gives the roof an outline.
                    let lip = tint(rgb, 0.62);
                    let open = |dx: i32, dy: i32| world.floor(Cell::new(x + dx, y + dy, z)) == 0;
                    if open(0, -1) {
                        list.push(block([fx, fy, base], [1.0, 0.14, 0.14], lip, alpha));
                    }
                    if open(0, 1) {
                        list.push(block([fx, fy + 0.86, base], [1.0, 0.14, 0.14], lip, alpha));
                    }
                    if open(-1, 0) {
                        list.push(block([fx, fy, base], [0.14, 1.0, 0.14], lip, alpha));
                    }
                    if open(1, 0) {
                        list.push(block([fx + 0.86, fy, base], [0.14, 1.0, 0.14], lip, alpha));
                    }
                }
                let wall = world.wall(c);
                if wall > 0 {
                    let wear = 0.6 + 0.4 * wall as f32 / crate::world::WALL_HP as f32;
                    // Two courses, so a wall reads as stacked blocks.
                    for course in 0..2 {
                        let h = LEVEL_HEIGHT / 2.0;
                        let shade = wear * grain(x * 2 + course, y, z) * if course == 0 { 0.94 } else { 1.0 };
                        list.push(block([fx, fy, base + h * course as f32], [1.0, 1.0, h - 0.02], tint([0.72, 0.68, 0.63], shade), alpha));
                    }
                }
                if world.ladder(c) {
                    let wood = [0.45, 0.28, 0.14];
                    for side in [0.2, 0.72] {
                        scene.blocks.push(block([fx + side, fy + 0.15, base], [0.08, 0.08, LEVEL_HEIGHT], wood, 1.0));
                    }
                    for rung in 0..5 {
                        scene.blocks.push(block([fx + 0.2, fy + 0.15, base + 0.15 + rung as f32 * 0.3], [0.6, 0.06, 0.06], wood, 1.0));
                    }
                }
            }
        }
    }
    if game.mode == Mode::Team && !game.running {
        scene.ghosts.push(block([W as f32 / 2.0 - 0.1, 0.0, 0.02], [0.2, H as f32, 0.02], [1.0, 1.0, 1.0], 0.7));
    }
}

pub fn scene(game: &Game, atlas: &Atlas) -> Scene {
    let mut scene = Scene::default();
    world(game, &mut scene);
    let blend = game.blend.clamp(0.0, 1.0);

    for f in &game.sim.fighters {
        let def = &game.sim.defs[f.kind];
        let x = f.prev.0 + (f.x - f.prev.0) * blend;
        let y = f.prev.1 + (f.y - f.prev.1) * blend;
        let base = f.z as f32 * LEVEL_HEIGHT - if game.sim.sheltered(f) { TRENCH_DEPTH } else { 0.0 };
        let team = TEAM_COLORS[f.side as usize % 4];
        let r = def.radius;
        scene.ghosts.push(block([x - r, y - r * 0.6, base + 0.01], [r * 2.0, r * 1.2, 0.01], [0.0; 3], 0.35));
        let frame = if f.attacking > 0.0 {
            3
        } else if f.moving {
            1 + ((game.time * def.speed as f64 * 2.2) as u32 + f.id) % 2
        } else {
            0
        };
        let flash = if f.hurt > 0.0 { 0.65 } else { 0.0 };
        scene.sprites.push(Inst {
            pos: [x, y, base],
            size: [SPRITE * f.facing, SPRITE, 0.0],
            color: [team[0], team[1], team[2], flash],
            uv: atlas.uv(frame, def.row),
        });
        // Three sparks circle the head of anyone stunned.
        if f.stun > 0.0 {
            for n in 0..3 {
                let (sin, cos) = ((game.time * 7.0) as f32 + n as f32 * std::f32::consts::TAU / 3.0).sin_cos();
                scene.blocks.push(block([x + cos * 0.4 - 0.06, y + sin * 0.2, base + SPRITE - 0.15], [0.12; 3], [1.0, 0.95, 0.3], 1.0));
            }
        }
        let health = (f.hp / def.hp).clamp(0.0, 1.0);
        // The special meter sits under the health bar and blinks when full.
        if f.meter > 0.0 {
            let full = f.meter >= 1.0;
            let colour = if full && (game.time * 6.0) as u64 % 2 == 0 { [1.0, 1.0, 0.85] } else { [1.0, 0.74, 0.12] };
            let tall = if full { 0.1 } else { 0.06 };
            scene.blocks.push(block([x - 0.45, y, base + SPRITE - 0.02], [0.9 * f.meter.min(1.0), 0.06, tall], colour, 1.0));
        }
        if health < 1.0 {
            let top = [x - 0.45, y, base + SPRITE + 0.1];
            scene.blocks.push(block(top, [0.9 * health, 0.06, 0.12], team, 1.0));
            scene.blocks.push(block([top[0] + 0.9 * health, y, top[2]], [0.9 * (1.0 - health), 0.06, 0.12], [0.1; 3], 1.0));
        }
    }

    for p in &game.sim.projectiles {
        let base = p.z as f32 * LEVEL_HEIGHT;
        // `turn` goes in the sprite's unused third size: the shader rotates by it.
        let sprite = |column: u32, size: f32, height: f32, width: f32, turn: f32| Inst {
            pos: [p.x, p.y, base + height],
            size: [width, size, turn],
            color: [0.0; 4],
            uv: atlas.uv(column, 8),
        };
        if p.radius > 0.0 {
            // A bomb has no front: it only leans the way it goes, and stays upright.
            let hop = ((game.time * 9.0 + p.x as f64).sin().abs() * 0.4) as f32;
            scene.sprites.push(sprite(7, 0.8, 0.7 + hop, 0.8 * p.vx.signum(), 0.0));
        } else {
            let turn = heading(p.vx, p.vy);
            match p.look {
                Look::Arrow => scene.sprites.push(sprite(5, 1.0, 0.45, 1.0, turn)),
                Look::Shuriken => scene.sprites.push(sprite(6, 0.6, 0.65, 0.6, turn)),
                // A musket ball trails sparks, so it can be seen where it came from.
                Look::Shot => {
                    let speed = p.vx.hypot(p.vy).max(0.01);
                    for (back, size) in [(0.0, 0.18), (0.28, 0.12), (0.5, 0.08)] {
                        let (x, y) = (p.x - p.vx / speed * back, p.y - p.vy / speed * back);
                        let half = size / 2.0;
                        scene.blocks.push(block([x - half, y - half, base + 0.9], [size; 3], [1.0, 0.92, 0.55], 1.0));
                    }
                }
            }
        }
    }

    for flip in &game.effects.flips {
        let frame = ((flip.age / flip.life * flip.frames as f32) as u32).min(flip.frames - 1);
        scene.sprites.push(Inst {
            pos: flip.pos,
            size: [flip.size * flip.facing, flip.size, 0.0],
            color: [0.0; 4],
            uv: atlas.uv(flip.first + frame, flip.row),
        });
    }
    for c in &game.effects.cubes {
        let half = c.size / 2.0;
        scene.blocks.push(block([c.pos[0] - half, c.pos[1] - half, c.pos[2]], [c.size; 3], c.color, 1.0));
    }
    debug_assert!(COLUMNS * CELL == atlas.width);
    scene
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fighter::roster;
    use crate::sim::{Projectile, Sim};

    #[test]
    fn atlas_has_team_colour_and_grows_by_rows() {
        let mut atlas = Atlas::built_in();
        assert_eq!((atlas.width, atlas.height), (256, 320));
        assert!(atlas.rgba.chunks(4).any(|p| p == [255, 0, 255, 255]), "team colour pixels");
        let row = atlas.add_row(&vec![0; 256 * 32 * 4]).unwrap();
        assert_eq!((row, atlas.height, atlas.version), (10, 352, 2));
        assert!(atlas.add_row(&[0; 4]).is_err());
        assert!(decode_png(b"not a png", 64).is_err());
        assert!(decode_png(include_bytes!("../../assets/graphics/atlas.png"), 64).is_err());
    }

    #[test]
    fn arrows_point_where_they_fly() {
        let mut game = Game::new(Sim::new(roster(), 1));
        // East, north (up the screen), west, south.
        for (vx, vy) in [(9.0, 0.0), (0.0, -9.0), (-9.0, 0.0), (0.0, 9.0)] {
            game.sim.projectiles.push(Projectile {
                x: 5.0,
                y: 5.0,
                z: 0,
                vx,
                vy,
                left: 5.0,
                power: 1.0,
                block_damage: 0,
                stun: 0.0,
                radius: 0.0,
                look: Look::Arrow,
                side: 0,
                owner: 0,
            });
        }
        let turns: Vec<f32> = scene(&game, &Atlas::built_in()).sprites.iter().map(|s| s.size[2]).collect();
        use std::f32::consts::{FRAC_PI_2, PI};
        for (got, want) in turns.iter().zip([0.0, FRAC_PI_2, PI, -FRAC_PI_2]) {
            assert!((got.sin() - want.sin()).abs() < 1e-4 && (got.cos() - want.cos()).abs() < 1e-4, "{got} != {want}");
        }
    }

    #[test]
    fn every_fighter_gets_a_sprite_inside_the_atlas() {
        let mut game = Game::new(Sim::new(roster(), 1));
        for k in 0..8 {
            game.sim.spawn(k, (k % 4) as u8, 5.5 + k as f32 * 2.0, 5.5).unwrap();
        }
        let scene = scene(&game, &Atlas::built_in());
        assert_eq!(scene.sprites.len(), 8);
        assert!(scene.sprites.iter().all(|s| s.uv[0] + s.uv[2] <= 1.0 && s.uv[1] + s.uv[3] <= 1.0));
    }
}
