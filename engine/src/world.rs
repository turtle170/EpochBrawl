//! The block grid: walls, floors, ladders, water and trenches, with sight, damage, collapse and paths.

use std::collections::VecDeque;

pub const W: i32 = 48;
pub const H: i32 = 32;
pub const LEVELS: i32 = 4;
/// World units between two floor levels.
pub const LEVEL_HEIGHT: f32 = 1.5;
pub const WALL_HP: u8 = 12;
pub const FLOOR_HP: u8 = 8;
/// A wall a fighter throws up is weaker than one the player places.
pub const BUILT_WALL_HP: u8 = 6;
/// Most tiles fighters can have built at once; beyond it the oldest goes.
pub const MAX_BUILT: usize = 40;
/// How far a slab can reach sideways from a block that stands on something.
const SPAN: u8 = 3;
pub const UNREACHABLE: u16 = u16::MAX;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cell {
    pub x: i32,
    pub y: i32,
    pub z: i32,
}

impl Cell {
    pub fn new(x: i32, y: i32, z: i32) -> Self {
        Self { x, y, z }
    }

    pub fn at(x: f32, y: f32, z: i32) -> Self {
        Self { x: x.floor() as i32, y: y.floor() as i32, z }
    }

    pub fn inside(self) -> bool {
        (0..W).contains(&self.x) && (0..H).contains(&self.y) && (0..LEVELS).contains(&self.z)
    }

    pub fn index(self) -> usize {
        ((self.z * H + self.y) * W + self.x) as usize
    }

    fn from_index(i: usize) -> Self {
        let i = i as i32;
        Self { x: i % W, y: (i / W) % H, z: i / (W * H) }
    }
}

const CELLS: usize = (W * H * LEVELS) as usize;

#[derive(Clone)]
pub struct World {
    /// Hit points of the wall block filling a cell; 0 means none.
    walls: Vec<u8>,
    /// Hit points of the slab at the bottom of a cell (levels above the ground).
    floors: Vec<u8>,
    /// A ladder in a cell leads to the cell above.
    ladders: Vec<bool>,
    water: Vec<bool>,
    /// Dug into the ground: still walkable, but it shelters whoever stands in it.
    trenches: Vec<bool>,
    /// Ground tiles fighters built, oldest first.
    built: VecDeque<Cell>,
    /// Bumped on every change, so cached paths know when to recompute.
    pub version: u32,
}

impl Default for World {
    fn default() -> Self {
        Self::new()
    }
}

impl World {
    pub fn new() -> Self {
        Self {
            walls: vec![0; CELLS],
            floors: vec![0; CELLS],
            ladders: vec![false; CELLS],
            water: vec![false; (W * H) as usize],
            trenches: vec![false; (W * H) as usize],
            built: VecDeque::new(),
            version: 1,
        }
    }

    pub fn wall(&self, c: Cell) -> u8 {
        if c.inside() { self.walls[c.index()] } else { 0 }
    }

    pub fn floor(&self, c: Cell) -> u8 {
        if c.inside() { self.floors[c.index()] } else { 0 }
    }

    pub fn ladder(&self, c: Cell) -> bool {
        c.inside() && self.ladders[c.index()]
    }

    pub fn water(&self, x: i32, y: i32) -> bool {
        Cell::new(x, y, 0).inside() && self.water[(y * W + x) as usize]
    }

    pub fn trench(&self, x: i32, y: i32) -> bool {
        Cell::new(x, y, 0).inside() && self.trenches[(y * W + x) as usize]
    }

    /// How many tiles fighters have built and still stand.
    pub fn built(&self) -> usize {
        self.built.len()
    }

    /// A fighter throws up a wall on the ground.
    pub fn build_wall(&mut self, c: Cell) {
        if c.z == 0 && c.inside() && self.walls[c.index()] == 0 && !self.water(c.x, c.y) {
            self.set_wall(c, BUILT_WALL_HP);
            self.record(c);
        }
    }

    /// A fighter digs a trench. Digging bumps no version: paths do not change.
    pub fn dig(&mut self, c: Cell) {
        if c.z == 0 && c.inside() && self.walls[c.index()] == 0 && !self.water(c.x, c.y) && !self.trench(c.x, c.y) {
            self.trenches[(c.y * W + c.x) as usize] = true;
            self.record(c);
        }
    }

    /// Take away everything fighters built; what the player placed stays.
    pub fn remove_built(&mut self) {
        while let Some(c) = self.built.pop_front() {
            self.demolish(c);
        }
    }

    fn record(&mut self, c: Cell) {
        self.built.push_back(c);
        while self.built.len() > MAX_BUILT {
            if let Some(old) = self.built.pop_front() {
                self.demolish(old);
            }
        }
    }

    fn demolish(&mut self, c: Cell) {
        let ground = (c.y * W + c.x) as usize;
        if self.trenches[ground] {
            self.trenches[ground] = false;
        } else {
            self.walls[c.index()] = 0;
            self.version += 1;
            // Anything resting on it falls.
            self.collapse(&mut Vec::new());
        }
    }

    /// The player or the map changed this ground tile, so it is no longer something a fighter built.
    fn forget(&mut self, c: Cell) {
        if c.z == 0 && c.inside() {
            self.trenches[(c.y * W + c.x) as usize] = false;
            self.built.retain(|b| *b != c);
        }
    }

    pub fn set_wall(&mut self, c: Cell, hp: u8) {
        if c.inside() {
            self.forget(c);
            self.walls[c.index()] = hp;
            self.version += 1;
        }
    }

    pub fn set_floor(&mut self, c: Cell, hp: u8) {
        if c.inside() && c.z > 0 {
            self.floors[c.index()] = hp;
            self.version += 1;
        }
    }

    pub fn set_ladder(&mut self, c: Cell, on: bool) {
        if c.inside() && c.z < LEVELS - 1 {
            self.forget(c);
            self.ladders[c.index()] = on;
            self.version += 1;
        }
    }

    pub fn set_water(&mut self, x: i32, y: i32, on: bool) {
        if Cell::new(x, y, 0).inside() {
            self.forget(Cell::new(x, y, 0));
            self.water[(y * W + x) as usize] = on;
            self.version += 1;
        }
    }

    /// Remove everything built on one tile.
    pub fn clear_tile(&mut self, x: i32, y: i32) {
        for z in 0..LEVELS {
            let c = Cell::new(x, y, z);
            if c.inside() {
                self.walls[c.index()] = 0;
                self.floors[c.index()] = 0;
                self.ladders[c.index()] = false;
            }
        }
        self.set_water(x, y, false);
    }

    /// Can a fighter stand here?
    pub fn walkable(&self, c: Cell) -> bool {
        if !c.inside() || self.walls[c.index()] > 0 {
            return false;
        }
        if c.z == 0 {
            !self.water(c.x, c.y)
        } else {
            self.floors[c.index()] > 0 || self.ladder(Cell::new(c.x, c.y, c.z - 1))
        }
    }

    /// Cells reachable in one step, written into `out`; returns how many.
    pub fn neighbours(&self, c: Cell, out: &mut [Cell; 10]) -> usize {
        let mut n = 0;
        let mut push = |cell: Cell| {
            out[n] = cell;
            n += 1;
        };
        let open = |dx: i32, dy: i32| self.walkable(Cell::new(c.x + dx, c.y + dy, c.z));
        for (dx, dy) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
            if open(dx, dy) {
                push(Cell::new(c.x + dx, c.y + dy, c.z));
            }
        }
        for (dx, dy) in [(1, 1), (-1, 1), (1, -1), (-1, -1)] {
            // No squeezing diagonally between two blocks.
            if open(dx, dy) && open(dx, 0) && open(0, dy) {
                push(Cell::new(c.x + dx, c.y + dy, c.z));
            }
        }
        let up = Cell::new(c.x, c.y, c.z + 1);
        if self.ladder(c) && self.walkable(up) {
            push(up);
        }
        let down = Cell::new(c.x, c.y, c.z - 1);
        if self.ladder(down) && self.walkable(down) {
            push(down);
        }
        n
    }

    /// Steps from every cell to the nearest goal.
    pub fn flow_field(&self, goals: impl IntoIterator<Item = Cell>) -> Vec<u16> {
        let mut field = vec![UNREACHABLE; CELLS];
        let mut queue = VecDeque::new();
        for goal in goals {
            if goal.inside() && field[goal.index()] != 0 {
                field[goal.index()] = 0;
                queue.push_back(goal);
            }
        }
        let mut next = [Cell::new(0, 0, 0); 10];
        while let Some(c) = queue.pop_front() {
            let d = field[c.index()] + 1;
            let n = self.neighbours(c, &mut next);
            for &cell in &next[..n] {
                if field[cell.index()] > d {
                    field[cell.index()] = d;
                    queue.push_back(cell);
                }
            }
        }
        field
    }

    /// The neighbour that gets closer to a goal, if the goal can be reached.
    pub fn next_step(&self, field: &[u16], from: Cell) -> Option<Cell> {
        if !from.inside() {
            return None;
        }
        let mut next = [Cell::new(0, 0, 0); 10];
        let n = self.neighbours(from, &mut next);
        let best = next[..n].iter().copied().min_by_key(|c| field[c.index()])?;
        (field[best.index()] < field[from.index()]).then_some(best)
    }

    /// The nearest cell within `radius` steps of `from` that passes `want`.
    pub fn search(&self, from: Cell, radius: u16, want: impl Fn(Cell) -> bool) -> Option<Cell> {
        if !from.inside() {
            return None;
        }
        let mut seen = vec![UNREACHABLE; CELLS];
        seen[from.index()] = 0;
        let mut queue = VecDeque::from([from]);
        let mut next = [Cell::new(0, 0, 0); 10];
        while let Some(c) = queue.pop_front() {
            if want(c) {
                return Some(c);
            }
            let d = seen[c.index()] + 1;
            if d > radius {
                continue;
            }
            let n = self.neighbours(c, &mut next);
            for &cell in &next[..n] {
                if seen[cell.index()] == UNREACHABLE {
                    seen[cell.index()] = d;
                    queue.push_back(cell);
                }
            }
        }
        None
    }

    /// The first block between two points, or None when the line is clear.
    pub fn blocker(&self, a: (f32, f32, i32), b: (f32, f32, i32)) -> Option<Cell> {
        let (dx, dy, dz) = (b.0 - a.0, b.1 - a.1, (b.2 - a.2) as f32);
        let steps = (dx.hypot(dy).max(dz.abs()) * 4.0).ceil().max(1.0) as i32;
        let mut level = a.2;
        for i in 1..=steps {
            let t = i as f32 / steps as f32;
            let cell = Cell::at(a.0 + dx * t, a.1 + dy * t, (a.2 as f32 + dz * t).round() as i32);
            // Slabs block sight between levels.
            if cell.z != level {
                let slab = Cell::new(cell.x, cell.y, cell.z.max(level));
                if self.floor(slab) > 0 && !self.ladder(Cell::new(slab.x, slab.y, slab.z - 1)) {
                    return Some(slab);
                }
                level = cell.z;
            }
            if self.wall(cell) > 0 {
                return Some(cell);
            }
        }
        None
    }

    pub fn line_of_sight(&self, a: (f32, f32, i32), b: (f32, f32, i32)) -> bool {
        self.blocker(a, b).is_none()
    }

    /// Damage the wall (or else the slab) in a cell. Returns every block destroyed, including those
    /// that fell because nothing held them up any more.
    pub fn damage(&mut self, c: Cell, amount: u8) -> Vec<Cell> {
        let mut gone = Vec::new();
        if !c.inside() || amount == 0 {
            return gone;
        }
        let i = c.index();
        let layer = if self.walls[i] > 0 { &mut self.walls } else { &mut self.floors };
        if layer[i] == 0 {
            return gone;
        }
        layer[i] = layer[i].saturating_sub(amount);
        if layer[i] == 0 {
            self.forget(c);
            self.version += 1;
            gone.push(c);
            self.collapse(&mut gone);
        }
        gone
    }

    /// Drop every block above ground that is no longer held, lowest level first.
    fn collapse(&mut self, gone: &mut Vec<Cell>) {
        for z in 1..LEVELS {
            let start = Cell::new(0, 0, z).index();
            let size = (W * H) as usize;
            let built = |world: &World, i: usize| world.walls[i] > 0 || world.floors[i] > 0;
            let mut reach = vec![u8::MAX; size];
            let mut queue = VecDeque::new();
            for local in 0..size {
                let i = start + local;
                let below = i - size;
                if built(self, i) && (self.walls[below] > 0 || self.ladders[below]) {
                    reach[local] = 0;
                    queue.push_back(local);
                }
            }
            while let Some(local) = queue.pop_front() {
                let c = Cell::from_index(start + local);
                for (dx, dy) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                    let other = Cell::new(c.x + dx, c.y + dy, z);
                    if !other.inside() || !built(self, other.index()) {
                        continue;
                    }
                    let o = other.index() - start;
                    if reach[o] > reach[local] + 1 && reach[local] < SPAN {
                        reach[o] = reach[local] + 1;
                        queue.push_back(o);
                    }
                }
            }
            for local in 0..size {
                let i = start + local;
                if built(self, i) && reach[local] == u8::MAX {
                    self.walls[i] = 0;
                    self.floors[i] = 0;
                    self.ladders[i] = false;
                    self.version += 1;
                    gone.push(Cell::from_index(i));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wall(world: &mut World, x: i32, y: i32, z: i32) {
        world.set_wall(Cell::new(x, y, z), WALL_HP);
    }

    #[test]
    fn walls_block_sight_and_walking() {
        let mut world = World::new();
        assert!(world.line_of_sight((1.5, 1.5, 0), (6.5, 1.5, 0)));
        wall(&mut world, 3, 1, 0);
        assert!(!world.walkable(Cell::new(3, 1, 0)));
        assert_eq!(world.blocker((1.5, 1.5, 0), (6.5, 1.5, 0)), Some(Cell::new(3, 1, 0)));
    }

    #[test]
    fn paths_go_around_walls_and_up_ladders() {
        let mut world = World::new();
        for y in 0..H - 1 {
            wall(&mut world, 5, y, 0);
        }
        let field = world.flow_field([Cell::new(10, 0, 0)]);
        assert!(field[Cell::new(0, 0, 0).index()] > 40, "has to walk round the end of the wall");

        world.set_floor(Cell::new(20, 20, 1), FLOOR_HP);
        let up = world.flow_field([Cell::new(20, 20, 1)]);
        assert_eq!(up[Cell::new(18, 20, 0).index()], UNREACHABLE);
        world.set_ladder(Cell::new(19, 20, 0), true);
        let up = world.flow_field([Cell::new(20, 20, 1)]);
        let mut at = Cell::new(18, 20, 0);
        for _ in 0..8 {
            if let Some(next) = world.next_step(&up, at) {
                at = next;
            }
        }
        assert_eq!(at, Cell::new(20, 20, 1));
    }

    #[test]
    fn destroying_a_support_drops_what_it_held() {
        let mut world = World::new();
        wall(&mut world, 10, 10, 0);
        wall(&mut world, 10, 10, 1);
        world.set_floor(Cell::new(11, 10, 1), FLOOR_HP);
        let gone = world.damage(Cell::new(10, 10, 0), WALL_HP);
        assert_eq!(gone.len(), 3);
        assert_eq!(world.wall(Cell::new(10, 10, 1)), 0);
        assert_eq!(world.floor(Cell::new(11, 10, 1)), 0);
    }

    #[test]
    fn outside_the_map_is_harmless() {
        let mut world = World::new();
        for c in [Cell::new(-1, 0, 0), Cell::new(W, 0, 0), Cell::new(0, 0, LEVELS), Cell::new(i32::MIN, 5, -9)] {
            assert!(!world.walkable(c));
            world.set_wall(c, WALL_HP);
            assert!(world.damage(c, 99).is_empty());
            assert!(world.next_step(&world.flow_field([c]), c).is_none());
        }
    }

    #[test]
    fn built_tiles_are_capped_and_removable_and_player_tiles_stay() {
        let mut w = World::new();
        w.set_wall(Cell::new(1, 1, 0), WALL_HP);
        for x in 0..MAX_BUILT as i32 + 1 {
            w.build_wall(Cell::new(x, 5, 0));
        }
        assert_eq!(w.built(), MAX_BUILT);
        assert_eq!(w.wall(Cell::new(0, 5, 0)), 0, "the oldest went first");
        assert_eq!(w.wall(Cell::new(1, 5, 0)), BUILT_WALL_HP);
        w.dig(Cell::new(3, 9, 0));
        assert!(w.trench(3, 9) && w.walkable(Cell::new(3, 9, 0)));
        w.remove_built();
        assert_eq!((w.built(), w.trench(3, 9), w.wall(Cell::new(5, 5, 0))), (0, false, 0));
        assert_eq!(w.wall(Cell::new(1, 1, 0)), WALL_HP);
    }

    #[test]
    fn editing_or_breaking_a_built_tile_forgets_it() {
        let mut w = World::new();
        let c = Cell::new(4, 4, 0);
        w.build_wall(c);
        w.damage(c, BUILT_WALL_HP);
        assert_eq!(w.built(), 0);
        w.build_wall(c);
        w.set_wall(c, WALL_HP); // the player painted over it
        w.remove_built();
        assert_eq!(w.wall(c), WALL_HP);
        w.clear_tile(4, 4);
        w.dig(c);
        w.set_water(4, 4, true);
        assert_eq!((w.built(), w.trench(4, 4)), (0, false));
    }
}
