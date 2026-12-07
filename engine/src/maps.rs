//! Ready-made buildings and preset maps.

use crate::world::{Cell, World, FLOOR_HP, H, W, WALL_HP};

pub const BUILDINGS: [&str; 4] = ["House", "Tower", "Hut", "Wall"];
pub const MAPS: [&str; 4] = ["Open field", "Village", "Forts", "River"];

fn size(kind: usize) -> (i32, i32) {
    match kind {
        0 => (7, 6),
        1 => (4, 4),
        2 => (4, 4),
        _ => (1, 6),
    }
}

/// A walled storey with openings, and the slab above it.
fn storey(world: &mut World, x: i32, y: i32, w: i32, h: i32, z: i32, openings: &[(i32, i32)], roof: bool) {
    for dy in 0..h {
        for dx in 0..w {
            let edge = dx == 0 || dy == 0 || dx == w - 1 || dy == h - 1;
            if edge && !openings.contains(&(dx, dy)) {
                world.set_wall(Cell::new(x + dx, y + dy, z), WALL_HP);
            }
            if roof {
                world.set_floor(Cell::new(x + dx, y + dy, z + 1), FLOOR_HP);
            }
        }
    }
}

/// Put building `kind` with its top-left tile at (x, y). The whole footprint must be on the map.
pub fn stamp(world: &mut World, kind: usize, x: i32, y: i32) -> bool {
    if kind >= BUILDINGS.len() {
        return false;
    }
    let (w, h) = size(kind);
    if x < 0 || y < 0 || x > W - w || y > H - h {
        return false;
    }
    for dy in 0..h {
        for dx in 0..w {
            world.clear_tile(x + dx, y + dy);
        }
    }
    match kind {
        // Two storeys: doors below, windows above, a roof to stand on.
        0 => {
            storey(world, x, y, w, h, 0, &[(3, 0), (3, 5), (0, 3)], true);
            storey(world, x, y, w, h, 1, &[(2, 5), (4, 5), (6, 2), (0, 2)], true);
            world.set_ladder(Cell::new(x + 1, y + 1, 0), true);
            world.set_ladder(Cell::new(x + 5, y + 1, 1), true);
        }
        // Three storeys and an open top.
        1 => {
            storey(world, x, y, w, h, 0, &[(1, 3), (2, 3)], true);
            storey(world, x, y, w, h, 1, &[(1, 3), (3, 1)], true);
            storey(world, x, y, w, h, 2, &[(2, 3), (0, 1)], true);
            world.set_ladder(Cell::new(x + 1, y + 1, 0), true);
            world.set_ladder(Cell::new(x + 2, y + 1, 1), true);
            world.set_ladder(Cell::new(x + 1, y + 2, 2), true);
        }
        2 => storey(world, x, y, w, h, 0, &[(1, 3), (3, 1)], true),
        _ => {
            for dy in 0..h {
                world.set_wall(Cell::new(x, y + dy, 0), WALL_HP);
            }
        }
    }
    true
}

/// Where to put the top-left corner so the building is centred on a tile.
pub fn centred(kind: usize, x: i32, y: i32) -> (i32, i32) {
    let (w, h) = size(kind.min(BUILDINGS.len() - 1));
    ((x - w / 2).clamp(0, W - w), (y - h / 2).clamp(0, H - h))
}

pub fn load(name: &str) -> Option<World> {
    let mut world = World::new();
    match MAPS.iter().position(|m| *m == name)? {
        0 => {}
        1 => {
            for (kind, x, y) in [(0, 8, 4), (2, 20, 3), (0, 31, 6), (1, 22, 13), (2, 7, 20), (0, 18, 23), (0, 33, 21)] {
                stamp(&mut world, kind, x, y);
            }
        }
        2 => {
            for (x, door) in [(14, 8), (33, 23)] {
                for y in 3..H - 3 {
                    if y.abs_diff(door) > 1 && y.abs_diff(H - 1 - door) > 1 {
                        world.set_wall(Cell::new(x, y, 0), WALL_HP);
                    }
                }
            }
            for (x, y) in [(8, 5), (8, 22), (36, 5), (36, 22)] {
                stamp(&mut world, 1, x, y);
            }
        }
        _ => {
            for y in 0..H {
                let bridge = (6..9).contains(&y) || (23..26).contains(&y);
                for x in 22..26 {
                    if !bridge {
                        world.set_water(x, y, true);
                    }
                }
            }
            for (kind, x, y) in [(2, 12, 13), (1, 17, 3), (2, 32, 14), (1, 28, 24)] {
                stamp(&mut world, kind, x, y);
            }
        }
    }
    Some(world)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::UNREACHABLE;

    /// Every floor of every building can be walked into from outside.
    #[test]
    fn buildings_can_be_entered_and_climbed() {
        for kind in 0..3 {
            let mut world = World::new();
            assert!(stamp(&mut world, kind, 10, 10));
            let outside = world.flow_field([Cell::new(0, 0, 0)]);
            let top = if kind == 2 { 1 } else { [2, 3][kind] };
            for z in 0..=top {
                let c = Cell::new(12, 12, z);
                assert!(world.walkable(c), "{} level {z} is not walkable", BUILDINGS[kind]);
                // The hut roof has no ladder.
                if !(kind == 2 && z == 1) {
                    assert_ne!(outside[c.index()], UNREACHABLE, "{} level {z} is cut off", BUILDINGS[kind]);
                }
            }
        }
    }

    #[test]
    fn maps_load_and_off_map_buildings_are_refused() {
        for name in MAPS {
            assert!(load(name).is_some(), "{name}");
        }
        assert!(load("nowhere").is_none());
        let mut world = World::new();
        assert!(!stamp(&mut world, 0, W - 2, 0));
        assert!(!stamp(&mut world, 0, -1, 0));
        assert!(!stamp(&mut world, 99, 5, 5));
    }
}
