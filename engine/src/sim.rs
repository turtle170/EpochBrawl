//! The headless battle: fixed 30 Hz ticks, deterministic for a given seed.

use crate::fighter::{FighterDef, Look, Move, MoveKind, BASIC, SLOTS, SPECIAL};
use crate::script::{self, Effect};
use crate::world::{Cell, World, H, UNREACHABLE, W};
use std::cell::RefCell;
use std::collections::HashMap;

pub const TICK: f32 = 1.0 / 30.0;
/// A fighter picks a new action this often.
pub const DECIDE_TICKS: u64 = 6;
pub const MAX_FIGHTERS: usize = 400;
pub const SIDES: usize = 4;

/// The hit of a combo that sets the victim free instead of stunning it.
const COMBO_LIMIT: u8 = 5;
/// Each further hit of a combo stuns this much as long as the one before.
const COMBO_FADE: f32 = 0.8;
/// Seconds a freed fighter cannot be stunned.
const GUARD: f32 = 1.5;
/// Damage of the third basic attack in a row.
const FINISHER: f32 = 1.8;
/// Seconds after the basic attack is ready again before the chain starts over.
const CHAIN_WINDOW: f32 = 0.9;

pub const MOVE_ACTIONS: usize = 8;
pub const SLOT_ACTIONS: usize = SLOTS + 1;
/// Times a fighter can build in one life.
pub const BUILD_USES: u8 = 2;
/// Damage that gets through to a shot fighter standing in a trench, and the pace of walking in one.
const TRENCH_SHOTS: f32 = 0.4;
const TRENCH_SPEED: f32 = 0.6;
pub const TARGET_ACTIONS: usize = 3;

pub mod movement {
    pub const STAY: u8 = 0;
    pub const APPROACH: u8 = 1;
    pub const RETREAT: u8 = 2;
    pub const STRAFE_LEFT: u8 = 3;
    pub const STRAFE_RIGHT: u8 = 4;
    pub const TO_ALLY: u8 = 5;
    pub const COVER: u8 = 6;
    pub const HIGH: u8 = 7;
}

pub mod target {
    pub const NEAREST: u8 = 0;
    pub const WEAKEST: u8 = 1;
    pub const HURT_ALLY: u8 = 2;
}

/// What a brain asks for. `slot` 0 means no move.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Action {
    pub movement: u8,
    pub slot: u8,
    pub target: u8,
}

/// Running totals a trainer reads and resets.
#[derive(Clone, Copy, Debug, Default)]
pub struct Tally {
    pub dealt: f32,
    pub taken: f32,
    pub healed: f32,
    pub kills: f32,
}

#[derive(Clone, Copy)]
struct Dash {
    vx: f32,
    vy: f32,
    left: f32,
    power: f32,
    block_damage: u8,
    stun: f32,
}

#[derive(Clone)]
pub struct Fighter {
    pub id: u32,
    pub kind: usize,
    pub side: u8,
    pub x: f32,
    pub y: f32,
    pub z: i32,
    /// Position one tick ago, for smooth drawing.
    pub prev: (f32, f32),
    pub hp: f32,
    pub cooldowns: [f32; SLOTS],
    pub action: Action,
    pub facing: f32,
    /// Seconds left of the attack pose.
    pub attacking: f32,
    /// Seconds left of the damage flash.
    pub hurt: f32,
    pub moving: bool,
    /// Seconds left unable to move or act.
    pub stun: f32,
    /// Seconds left in which no hit can stun.
    pub guard: f32,
    /// Hits taken in the current combo.
    pub combo: u8,
    /// Which basic attack of the chain comes next: 0, 1 or 2.
    pub chain: u8,
    chain_left: f32,
    /// 0 to 1; a full meter unlocks the special.
    pub meter: f32,
    pub builds_left: u8,
    pub tally: Tally,
    dash: Option<Dash>,
    /// Where "take cover" is heading.
    cover: Option<Cell>,
}

impl Fighter {
    pub fn alive(&self) -> bool {
        self.hp > 0.0
    }

    pub fn pos(&self) -> (f32, f32, i32) {
        (self.x, self.y, self.z)
    }

    pub fn cell(&self) -> Cell {
        Cell::at(self.x, self.y, self.z)
    }

    fn distance(&self, other: &Fighter) -> f32 {
        (self.x - other.x).hypot(self.y - other.y)
    }
}

#[derive(Clone, Copy)]
pub struct Projectile {
    pub x: f32,
    pub y: f32,
    pub z: i32,
    pub vx: f32,
    pub vy: f32,
    pub(crate) left: f32,
    pub(crate) power: f32,
    pub(crate) block_damage: u8,
    pub(crate) stun: f32,
    /// Above zero the projectile is a bomb with this blast radius.
    pub radius: f32,
    pub look: Look,
    pub(crate) side: u8,
    pub(crate) owner: u32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum EventKind {
    Swing,
    Bow,
    Musket,
    Heal,
    Explosion,
    Break,
    Hit,
    Death,
    Dash,
    /// A move that hits all around its user.
    Burst,
    /// A special is being used.
    Special,
}

#[derive(Clone, Copy, Debug)]
pub struct Event {
    pub kind: EventKind,
    pub x: f32,
    pub y: f32,
    pub z: i32,
    pub side: u8,
    pub facing: f32,
    pub radius: f32,
}

/// Small deterministic generator (xorshift).
#[derive(Clone)]
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Self(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    pub fn next_u64(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    /// Uniform in [0, 1).
    pub fn f32(&mut self) -> f32 {
        (self.next_u64() >> 40) as f32 / (1u64 << 24) as f32
    }

    pub fn below(&mut self, n: usize) -> usize {
        (self.next_u64() % n.max(1) as u64) as usize
    }
}

pub struct Sim {
    pub world: World,
    pub defs: Vec<FighterDef>,
    pub fighters: Vec<Fighter>,
    pub projectiles: Vec<Projectile>,
    pub events: Vec<Event>,
    pub tick: u64,
    pub rng: Rng,
    next_id: u32,
    /// Per side: path distances to the nearest enemy.
    paths: Vec<Vec<u16>>,
    high: Vec<u16>,
    paths_version: u32,
    /// Paths to cover tiles, by tile, valid for one version of the world. Fighters ask every tick.
    cover_fields: RefCell<(u32, HashMap<usize, Vec<u16>>)>,
}

/// The most cover paths remembered at once.
const COVER_PATHS: usize = 32;

impl Sim {
    pub fn new(defs: Vec<FighterDef>, seed: u64) -> Self {
        Self {
            world: World::new(),
            defs,
            fighters: Vec::new(),
            projectiles: Vec::new(),
            events: Vec::new(),
            tick: 0,
            rng: Rng::new(seed),
            next_id: 1,
            paths: vec![Vec::new(); SIDES],
            high: Vec::new(),
            paths_version: 0,
            cover_fields: Default::default(),
        }
    }

    /// Place a fighter. None if the tile cannot be stood on or the field is full.
    pub fn spawn(&mut self, kind: usize, side: u8, x: f32, y: f32) -> Option<u32> {
        if kind >= self.defs.len() || side as usize >= SIDES || !x.is_finite() || !y.is_finite() {
            return None;
        }
        if self.fighters.len() >= MAX_FIGHTERS || !self.world.walkable(Cell::at(x, y, 0)) {
            return None;
        }
        let id = self.next_id;
        self.next_id += 1;
        self.fighters.push(Fighter {
            id,
            kind,
            side,
            x,
            y,
            z: 0,
            prev: (x, y),
            hp: self.defs[kind].hp,
            cooldowns: [0.0; SLOTS],
            action: Action::default(),
            facing: if x < W as f32 / 2.0 { 1.0 } else { -1.0 },
            attacking: 0.0,
            hurt: 0.0,
            moving: false,
            stun: 0.0,
            guard: 0.0,
            combo: 0,
            chain: 0,
            chain_left: 0.0,
            meter: 0.0,
            builds_left: BUILD_USES,
            tally: Tally::default(),
            dash: None,
            cover: None,
        });
        Some(id)
    }

    pub fn index_of(&self, id: u32) -> Option<usize> {
        self.fighters.binary_search_by_key(&id, |f| f.id).ok()
    }

    /// Remove the dead. Indices change; ids do not.
    pub fn sweep(&mut self) {
        self.fighters.retain(|f| f.alive());
    }

    pub fn clear(&mut self) {
        self.world.remove_built();
        self.fighters.clear();
        self.projectiles.clear();
        self.events.clear();
    }

    /// Living fighters per side.
    pub fn sides(&self) -> [usize; SIDES] {
        let mut counts = [0; SIDES];
        for f in self.fighters.iter().filter(|f| f.alive()) {
            counts[f.side as usize] += 1;
        }
        counts
    }

    fn enemies(&self, i: usize) -> impl Iterator<Item = (usize, &Fighter)> {
        let side = self.fighters[i].side;
        self.fighters.iter().enumerate().filter(move |(_, f)| f.alive() && f.side != side)
    }

    fn allies(&self, i: usize) -> impl Iterator<Item = (usize, &Fighter)> {
        let side = self.fighters[i].side;
        self.fighters.iter().enumerate().filter(move |(j, f)| *j != i && f.alive() && f.side == side)
    }

    /// Enemies by distance, floors counting as extra distance.
    pub fn nearest_enemy(&self, i: usize) -> Option<usize> {
        let me = &self.fighters[i];
        self.enemies(i)
            .map(|(j, f)| (j, me.distance(f) + (me.z - f.z).abs() as f32 * 4.0))
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(j, _)| j)
    }

    fn reaches(&self, i: usize, j: usize, m: &Move) -> bool {
        let (a, b) = (&self.fighters[i], &self.fighters[j]);
        let reach = m.reach() + self.defs[a.kind].radius + self.defs[b.kind].radius;
        if a.distance(b) > reach {
            return false;
        }
        match m.kind {
            // Hand to hand and charges stay on one floor.
            MoveKind::Melee | MoveKind::Dash | MoveKind::Burst if a.z != b.z => false,
            // Anything that breaks blocks may be aimed at someone behind them.
            _ => m.block_damage > 0 || self.world.line_of_sight(a.pos(), b.pos()),
        }
    }

    /// Whom move `m` would act on for a given target choice.
    fn pick_target(&self, i: usize, m: &Move, choice: u8) -> Option<usize> {
        if m.heals() {
            let hurt = |f: &Fighter| f.hp / self.defs[f.kind].hp;
            return self
                .allies(i)
                .chain(std::iter::once((i, &self.fighters[i])))
                .filter(|(j, f)| hurt(f) < 0.95 && (*j == i || self.reaches(i, *j, m)))
                .min_by(|a, b| hurt(a.1).total_cmp(&hurt(b.1)))
                .map(|(j, _)| j);
        }
        let me = &self.fighters[i];
        let in_reach = self.enemies(i).filter(|(j, _)| self.reaches(i, *j, m));
        // Building always faces the nearest, so what is offered is what happens.
        if choice == target::WEAKEST && !m.builds() {
            in_reach.min_by(|a, b| a.1.hp.total_cmp(&b.1.hp)).map(|(j, _)| j)
        } else {
            in_reach.min_by(|a, b| me.distance(a.1).total_cmp(&me.distance(b.1))).map(|(j, _)| j)
        }
    }

    /// Bit 0 (no move) is always set; bit n is set when move n can be used right now.
    pub fn usable(&self, i: usize) -> u8 {
        let f = &self.fighters[i];
        let mut mask = 1;
        for (slot, m) in self.defs[f.kind].all_moves() {
            if (slot != SPECIAL || f.meter >= 1.0) && f.cooldowns[slot] <= 0.0 && m.broken.get().is_none()
                && self.pick_target(i, m, target::NEAREST).is_some_and(|t| !m.builds() || !self.build_cells(i, t, m).is_empty())
            {
                mask |= 1 << (slot + 1);
            }
        }
        mask
    }

    /// The tiles building move `m` would fill, facing fighter `t`. Empty when it cannot be used.
    fn build_cells(&self, i: usize, t: usize, m: &Move) -> Vec<Cell> {
        let (me, to) = (&self.fighters[i], &self.fighters[t]);
        if me.builds_left == 0 || me.z != 0 {
            return Vec::new();
        }
        let (dx, dy) = (to.x - me.x, to.y - me.y);
        let length = dx.hypot(dy).max(0.01);
        let (dx, dy) = (dx / length, dy / length);
        // Across the line to the enemy, snapped to the grid.
        let (ax, ay) = if dx.abs() >= dy.abs() { (0, 1) } else { (1, 0) };
        let wall = m.kind == MoveKind::Wall;
        // 1.5 tiles ahead is always past the builder's own tile.
        let first = if wall { Cell::at(me.x + dx * 1.5, me.y + dy * 1.5, 0) } else { me.cell() };
        let free = |c: &Cell| {
            let open = c.inside() && !self.world.water(c.x, c.y) && self.world.wall(*c) == 0 && !self.world.ladder(*c) && !self.world.trench(c.x, c.y);
            // A wall must not close on anybody.
            let occupied = || {
                self.fighters.iter().any(|f| {
                    let (nx, ny) = (f.x.clamp(c.x as f32, c.x as f32 + 1.0), f.y.clamp(c.y as f32, c.y as f32 + 1.0));
                    f.alive() && f.z == 0 && (f.x - nx).hypot(f.y - ny) < self.defs[f.kind].radius
                })
            };
            open && !(wall && occupied())
        };
        [first, Cell::new(first.x + ax, first.y + ay, 0)].into_iter().filter(free).collect()
    }

    /// Give a fighter its action until the next decision.
    pub fn act(&mut self, i: usize, action: Action) {
        let action = Action {
            movement: action.movement.min(MOVE_ACTIONS as u8 - 1),
            slot: action.slot.min(SLOTS as u8),
            target: action.target.min(TARGET_ACTIONS as u8 - 1),
        };
        let cover = (action.movement == movement::COVER).then(|| self.find_cover(i)).flatten();
        let f = &mut self.fighters[i];
        f.action = action;
        f.cover = cover;
    }

    /// Standing in a trench.
    pub fn sheltered(&self, f: &Fighter) -> bool {
        let c = f.cell();
        f.z == 0 && self.world.trench(c.x, c.y)
    }

    fn find_cover(&self, i: usize) -> Option<Cell> {
        let enemy = self.nearest_enemy(i)?;
        let from = self.fighters[enemy].pos();
        self.world.search(self.fighters[i].cell(), 7, |c| {
            (c.z == 0 && self.world.trench(c.x, c.y)) || !self.world.line_of_sight(from, (c.x as f32 + 0.5, c.y as f32 + 0.5, c.z))
        })
    }

    fn refresh_paths(&mut self) {
        if self.tick % 10 != 0 && self.paths_version == self.world.version && !self.high.is_empty() {
            return;
        }
        if self.paths_version != self.world.version || self.high.is_empty() {
            let world = &self.world;
            let roofs = (1..crate::world::LEVELS)
                .flat_map(|z| (0..H).flat_map(move |y| (0..W).map(move |x| Cell::new(x, y, z))))
                .filter(|c| world.walkable(*c));
            self.high = world.flow_field(roofs);
            self.paths_version = world.version;
        }
        let present = self.sides();
        for side in 0..SIDES {
            if present[side] == 0 {
                self.paths[side].clear();
                continue;
            }
            let goals = self.fighters.iter().filter(|f| f.alive() && f.side as usize != side).map(|f| f.cell());
            self.paths[side] = self.world.flow_field(goals);
        }
    }

    /// Direction to head in this tick, and a floor change if standing on a ladder.
    fn heading(&self, i: usize) -> (f32, f32, Option<i32>) {
        let me = &self.fighters[i];
        let enemy = self.nearest_enemy(i).map(|j| &self.fighters[j]);
        let towards = |x: f32, y: f32| (x - me.x, y - me.y, None);
        let along = |field: &[u16]| -> Option<(f32, f32, Option<i32>)> {
            let here = me.cell();
            if field.is_empty() || !here.inside() || field[here.index()] == UNREACHABLE {
                return None;
            }
            let next = self.world.next_step(field, here)?;
            let (cx, cy) = (next.x as f32 + 0.5, next.y as f32 + 0.5);
            if next.z != here.z {
                // Climb from the middle of the ladder tile.
                let (dx, dy) = (here.x as f32 + 0.5 - me.x, here.y as f32 + 0.5 - me.y);
                return Some(if dx.hypot(dy) < 0.2 { (0.0, 0.0, Some(next.z)) } else { (dx, dy, None) });
            }
            Some((cx - me.x, cy - me.y, None))
        };
        match me.action.movement {
            movement::APPROACH => {
                let Some(e) = enemy else { return (0.0, 0.0, None) };
                if e.z == me.z && self.world.line_of_sight(me.pos(), e.pos()) {
                    towards(e.x, e.y)
                } else {
                    along(&self.paths[me.side as usize]).unwrap_or_else(|| towards(e.x, e.y))
                }
            }
            movement::RETREAT => enemy.map_or((0.0, 0.0, None), |e| (me.x - e.x, me.y - e.y, None)),
            movement::STRAFE_LEFT => enemy.map_or((0.0, 0.0, None), |e| (e.y - me.y, me.x - e.x, None)),
            movement::STRAFE_RIGHT => enemy.map_or((0.0, 0.0, None), |e| (me.y - e.y, e.x - me.x, None)),
            movement::TO_ALLY => {
                let hurt = |f: &Fighter| f.hp / self.defs[f.kind].hp;
                match self.allies(i).min_by(|a, b| hurt(a.1).total_cmp(&hurt(b.1))) {
                    Some((_, a)) if me.distance(a) > 1.2 => towards(a.x, a.y),
                    _ => (0.0, 0.0, None),
                }
            }
            movement::COVER => match me.cover {
                Some(c) if c != me.cell() => {
                    let mut cache = self.cover_fields.borrow_mut();
                    if cache.0 != self.world.version || cache.1.len() >= COVER_PATHS {
                        *cache = (self.world.version, HashMap::new());
                    }
                    let field = cache.1.entry(c.index()).or_insert_with(|| self.world.flow_field([c]));
                    along(field).unwrap_or((0.0, 0.0, None))
                }
                _ => (0.0, 0.0, None),
            },
            movement::HIGH => along(&self.high).unwrap_or((0.0, 0.0, None)),
            _ => (0.0, 0.0, None),
        }
    }

    fn stands(&self, x: f32, y: f32, z: i32, radius: f32, dx: f32, dy: f32) -> bool {
        // Keep the body, not just the centre, out of blocks.
        let ahead = |d: f32| if d == 0.0 { 0.0 } else { d.signum() * radius * 0.6 };
        self.world.walkable(Cell::at(x + ahead(dx), y + ahead(dy), z))
    }

    /// Move by (dx, dy), sliding along blocks. Returns true if anything stopped it.
    fn slide(&mut self, i: usize, dx: f32, dy: f32) -> bool {
        let f = &self.fighters[i];
        let (mut x, mut y, z, radius) = (f.x, f.y, f.z, self.defs[f.kind].radius);
        let mut stopped = false;
        if dx != 0.0 {
            if self.stands(x + dx, y, z, radius, dx, 0.0) {
                x += dx;
            } else {
                stopped = true;
            }
        }
        if dy != 0.0 {
            if self.stands(x, y + dy, z, radius, 0.0, dy) {
                y += dy;
            } else {
                stopped = true;
            }
        }
        let f = &mut self.fighters[i];
        f.x = x;
        f.y = y;
        stopped
    }

    fn event(&mut self, kind: EventKind, at: (f32, f32, i32), side: u8, facing: f32, radius: f32) {
        self.events.push(Event { kind, x: at.0, y: at.1, z: at.2, side, facing, radius });
    }

    /// Reduce health and stun for `stun` seconds. `by` is credited for the damage and the kill.
    pub fn hurt(&mut self, i: usize, amount: f32, by: u32, stun: f32) {
        let armor = self.defs[self.fighters[i].kind].armor;
        let f = &mut self.fighters[i];
        if !f.alive() || amount <= 0.0 {
            return;
        }
        let dealt = (amount * (1.0 - armor)).min(f.hp);
        f.hp -= dealt;
        f.hurt = 0.15;
        f.tally.taken += dealt;
        f.meter = (f.meter + dealt / 150.0).min(1.0);
        if stun > 0.0 && f.guard <= 0.0 {
            f.combo += 1;
            if f.combo >= COMBO_LIMIT {
                (f.stun, f.combo, f.guard) = (0.0, 0, GUARD);
            } else {
                f.stun = f.stun.max(stun * COMBO_FADE.powi(f.combo as i32 - 1));
                f.dash = None;
            }
        }
        let (at, side, dead) = (f.pos(), f.side, !f.alive());
        if let Some(a) = self.index_of(by) {
            if self.fighters[a].side != side {
                self.fighters[a].tally.dealt += dealt;
                self.fighters[a].meter = (self.fighters[a].meter + dealt / 100.0).min(1.0);
                if dead {
                    self.fighters[a].tally.kills += 1.0;
                }
            }
        }
        self.event(if dead { EventKind::Death } else { EventKind::Hit }, at, side, 1.0, 0.0);
    }

    pub fn heal(&mut self, i: usize, amount: f32, by: u32) {
        let max = self.defs[self.fighters[i].kind].hp;
        let f = &mut self.fighters[i];
        if !f.alive() || amount <= 0.0 {
            return;
        }
        let healed = amount.min(max - f.hp).max(0.0);
        f.hp += healed;
        let (at, side) = (f.pos(), f.side);
        if let Some(a) = self.index_of(by) {
            self.fighters[a].tally.healed += healed;
            self.fighters[a].meter = (self.fighters[a].meter + healed / 100.0).min(1.0);
        }
        self.event(EventKind::Heal, at, side, 1.0, 0.0);
    }

    /// Push a fighter away from a point without moving it into blocks.
    pub fn knock(&mut self, i: usize, from: (f32, f32), distance: f32) {
        let f = &self.fighters[i];
        let (dx, dy) = (f.x - from.0, f.y - from.1);
        let length = dx.hypot(dy);
        if length > 0.01 {
            self.slide(i, dx / length * distance, dy / length * distance);
        }
    }

    pub fn damage_block(&mut self, cell: Cell, amount: u8) {
        for c in self.world.damage(cell, amount) {
            self.event(EventKind::Break, (c.x as f32 + 0.5, c.y as f32 + 0.5, c.z), 0, 1.0, 0.0);
        }
    }

    /// Hurt every enemy of `side` near a point and break the blocks there.
    pub fn explode(&mut self, at: (f32, f32, i32), radius: f32, power: f32, block_damage: u8, stun: f32, side: u8, owner: u32) {
        self.event(EventKind::Explosion, at, side, 1.0, radius);
        self.blast(at, radius, power, block_damage, stun, side, owner);
    }

    /// The damage of an explosion or a burst, without its look.
    fn blast(&mut self, at: (f32, f32, i32), radius: f32, power: f32, block_damage: u8, stun: f32, side: u8, owner: u32) {
        for j in 0..self.fighters.len() {
            let f = &self.fighters[j];
            if f.alive() && f.side != side && f.z == at.2 && (f.x - at.0).hypot(f.y - at.1) <= radius + self.defs[f.kind].radius {
                self.hurt(j, power, owner, stun);
                self.knock(j, (at.0, at.1), 0.5);
            }
        }
        let r = radius.ceil() as i32;
        let centre = Cell::at(at.0, at.1, at.2);
        for y in -r..=r {
            for x in -r..=r {
                let c = Cell::new(centre.x + x, centre.y + y, centre.z);
                if (c.x as f32 + 0.5 - at.0).hypot(c.y as f32 + 0.5 - at.1) <= radius {
                    self.damage_block(c, block_damage);
                }
            }
        }
    }

    pub fn shoot(&mut self, i: usize, to: (f32, f32), m: &Move) {
        let f = &self.fighters[i];
        let (dx, dy) = (to.0 - f.x, to.1 - f.y);
        let length = dx.hypot(dy).max(0.01);
        let bomb = m.kind == MoveKind::Explosion;
        let speed = match m.look {
            _ if bomb => 9.0,
            Look::Arrow => 17.0,
            Look::Shot => 36.0,
            Look::Shuriken => 13.0,
        };
        let projectile = Projectile {
            x: f.x,
            y: f.y,
            z: f.z,
            vx: dx / length * speed,
            vy: dy / length * speed,
            left: if bomb { length.min(m.range) } else { m.range + 1.0 },
            power: m.power,
            block_damage: m.block_damage,
            stun: m.stun,
            radius: if bomb { m.radius.max(0.5) } else { 0.0 },
            look: m.look,
            side: f.side,
            owner: f.id,
        };
        let (at, side, facing) = (f.pos(), f.side, f.facing);
        self.projectiles.push(projectile);
        let kind = if !bomb && m.look == Look::Shot { EventKind::Musket } else { EventKind::Bow };
        self.event(kind, at, side, facing, 0.0);
    }

    /// Carry out a built-in move on fighter `t`.
    fn perform(&mut self, i: usize, t: usize, m: &Move) {
        let (from, side, id, facing) = {
            let f = &self.fighters[i];
            (f.pos(), f.side, f.id, f.facing)
        };
        let to = self.fighters[t].pos();
        match m.kind {
            MoveKind::Melee => {
                self.event(EventKind::Swing, from, side, facing, m.range);
                match self.world.blocker(from, to) {
                    Some(cell) => self.damage_block(cell, m.block_damage),
                    None => {
                        self.hurt(t, m.power, id, m.stun);
                        self.knock(t, (from.0, from.1), 0.25);
                    }
                }
            }
            MoveKind::Projectile => {
                // A fan of `count` shots, centred on the target.
                let (dx, dy) = (to.0 - from.0, to.1 - from.1);
                for n in 0..m.count.max(1) {
                    let (sin, cos) = ((n as f32 - (m.count.max(1) - 1) as f32 / 2.0) * 0.16).sin_cos();
                    self.shoot(i, (from.0 + dx * cos - dy * sin, from.1 + dx * sin + dy * cos), m);
                }
            }
            MoveKind::Explosion => self.shoot(i, (to.0, to.1), m),
            MoveKind::Heal if m.radius > 0.0 => {
                for j in 0..self.fighters.len() {
                    let f = &self.fighters[j];
                    if f.side == side && f.z == from.2 && (f.x - from.0).hypot(f.y - from.1) <= m.radius + self.defs[f.kind].radius {
                        self.heal(j, m.power, id);
                    }
                }
            }
            MoveKind::Heal => self.heal(t, m.power, id),
            MoveKind::Wall | MoveKind::Trench => {
                for c in self.build_cells(i, t, m) {
                    if m.kind == MoveKind::Wall {
                        self.world.build_wall(c);
                    } else {
                        self.world.dig(c);
                    }
                    self.event(EventKind::Break, (c.x as f32 + 0.5, c.y as f32 + 0.5, 0), side, facing, 0.0);
                }
                self.fighters[i].builds_left = self.fighters[i].builds_left.saturating_sub(1);
            }
            MoveKind::Burst => {
                self.event(EventKind::Burst, from, side, facing, m.radius);
                self.blast(from, m.radius, m.power, m.block_damage, m.stun, side, id);
            }
            MoveKind::Dash => {
                let (dx, dy) = (to.0 - from.0, to.1 - from.1);
                let length = dx.hypot(dy).max(0.01);
                self.fighters[i].dash = Some(Dash {
                    vx: dx / length * 13.0,
                    vy: dy / length * 13.0,
                    left: m.range,
                    power: m.power,
                    block_damage: m.block_damage,
                    stun: m.stun,
                });
                self.event(EventKind::Dash, from, side, facing, 0.0);
            }
        }
    }

    fn try_move(&mut self, i: usize) {
        let f = &self.fighters[i];
        let Some(slot) = (f.action.slot as usize).checked_sub(1) else { return };
        if f.stun > 0.0 || f.dash.is_some() || f.cooldowns[slot] > 0.0 || (slot == SPECIAL && f.meter < 1.0) {
            return;
        }
        let Some(mut m) = self.defs[f.kind].slot(slot).cloned() else { return };
        if m.broken.get().is_some() {
            return;
        }
        let Some(t) = self.pick_target(i, &m, f.action.target) else { return };
        if m.builds() && self.build_cells(i, t, &m).is_empty() {
            return;
        }
        let dx = self.fighters[t].x - self.fighters[i].x;
        let f = &mut self.fighters[i];
        let mut cooldown = m.cooldown;
        let mut finisher = false;
        if slot == BASIC {
            if f.chain_left <= 0.0 {
                f.chain = 0;
            }
            finisher = f.chain == 2;
            if finisher {
                m.power *= FINISHER;
                m.stun = (m.stun * 2.0).min(1.2);
                cooldown *= 2.0;
            }
            f.chain = (f.chain + 1) % 3;
            f.chain_left = cooldown + CHAIN_WINDOW;
        }
        f.cooldowns[slot] = cooldown;
        f.attacking = 0.25;
        if dx.abs() > 0.05 {
            f.facing = dx.signum();
        }
        let (at, side, facing) = (f.pos(), f.side, f.facing);
        if slot == SPECIAL {
            f.meter = 0.0;
            self.event(EventKind::Special, at, side, facing, 0.0);
        }
        match &m.script {
            Some(source) => self.perform_script(i, t, &m, source),
            None => self.perform(i, t, &m),
        }
        if finisher && m.kind == MoveKind::Melee {
            self.knock(t, (at.0, at.1), 0.8);
        }
    }

    /// Run a player's move and apply what it asks for, never beyond what the move declares:
    /// damage (or healing) adds up to at most `power`, blocks are damaged once, and nothing lands
    /// further than `range`.
    fn perform_script(&mut self, i: usize, t: usize, m: &Move, source: &str) {
        let body = |f: &Fighter, max_hp: f32| script::Body { x: f.x, y: f.y, hp: f.hp, max_hp };
        let (me, target) = (&self.fighters[i], &self.fighters[t]);
        let (from, to) = (me.pos(), target.pos());
        let (side, id, facing) = (me.side, me.id, me.facing);
        let context = script::Context {
            me: body(me, self.defs[me.kind].hp),
            target: body(target, self.defs[target.kind].hp),
            range: m.range,
            power: m.power,
            radius: m.radius,
            block_damage: m.block_damage,
            roll: self.rng.f32(),
        };
        let effects = match script::run(source, &context) {
            Ok(effects) => effects,
            Err(why) => {
                let _ = m.broken.set(why);
                return;
            }
        };
        let mut left = m.power;
        let mut blocks = m.block_damage;
        // NaN and negatives spend nothing.
        let mut spend = |wanted: f32| {
            let given = wanted.max(0.0).min(left);
            left -= given;
            given
        };
        for effect in effects {
            match effect {
                Effect::Heal(amount) if m.heals() => self.heal(t, spend(amount), id),
                // A healing move's target is a friend: it can do nothing but heal.
                _ if m.heals() => {}
                Effect::Heal(_) => {}
                Effect::Hit(damage) => {
                    self.event(EventKind::Swing, from, side, facing, m.range);
                    match self.world.blocker(from, to) {
                        Some(cell) => self.damage_block(cell, std::mem::take(&mut blocks)),
                        None => self.hurt(t, spend(damage), id, m.stun),
                    }
                }
                Effect::Shoot { damage, angle } => {
                    let angle = if angle.is_finite() { angle.clamp(-60.0, 60.0).to_radians() } else { 0.0 };
                    let (dx, dy) = (to.0 - from.0, to.1 - from.1);
                    let aim = (from.0 + dx * angle.cos() - dy * angle.sin(), from.1 + dx * angle.sin() + dy * angle.cos());
                    let shot = Move {
                        kind: MoveKind::Projectile,
                        power: spend(damage),
                        block_damage: std::mem::take(&mut blocks),
                        count: 1,
                        ..m.clone()
                    };
                    self.shoot(i, aim, &shot);
                }
                Effect::Explode { damage, x, y } => {
                    if !x.is_finite() || !y.is_finite() {
                        continue;
                    }
                    let (dx, dy) = (x - from.0, y - from.1);
                    let scale = (m.range / dx.hypot(dy).max(0.01)).min(1.0);
                    let at = (from.0 + dx * scale, from.1 + dy * scale, from.2);
                    let damage = spend(damage);
                    self.explode(at, m.radius, damage, std::mem::take(&mut blocks), m.stun, side, id);
                }
                Effect::Knock(distance) => self.knock(t, (from.0, from.1), distance.max(0.0).min(2.0)),
                Effect::Dash(damage) => {
                    let (dx, dy) = (to.0 - from.0, to.1 - from.1);
                    let length = dx.hypot(dy).max(0.01);
                    self.fighters[i].dash = Some(Dash {
                        vx: dx / length * 13.0,
                        vy: dy / length * 13.0,
                        left: m.range,
                        power: spend(damage),
                        block_damage: std::mem::take(&mut blocks),
                        stun: m.stun,
                    });
                    self.event(EventKind::Dash, from, side, facing, 0.0);
                }
            }
        }
    }

    fn dash_step(&mut self, i: usize, mut dash: Dash) {
        let step = (dash.vx * TICK, dash.vy * TICK);
        let (side, id, z, radius, from) = {
            let f = &self.fighters[i];
            (f.side, f.id, f.z, self.defs[f.kind].radius, (f.x, f.y))
        };
        if self.slide(i, step.0, step.1) {
            let ahead = Cell::at(from.0 + step.0.signum() * (radius + 0.4), from.1 + step.1.signum() * (radius + 0.4), z);
            self.damage_block(ahead, dash.block_damage);
            self.fighters[i].dash = None;
            return;
        }
        let me = (self.fighters[i].x, self.fighters[i].y);
        let hit = self.fighters.iter().position(|f| {
            f.alive() && f.side != side && f.z == z && (f.x - me.0).hypot(f.y - me.1) <= radius + self.defs[f.kind].radius + 0.25
        });
        if let Some(j) = hit {
            self.hurt(j, dash.power, id, dash.stun);
            self.knock(j, from, 0.8);
            self.fighters[i].dash = None;
            return;
        }
        dash.left -= step.0.hypot(step.1);
        self.fighters[i].dash = (dash.left > 0.0).then_some(dash);
    }

    fn move_projectiles(&mut self) {
        let mut live = std::mem::take(&mut self.projectiles);
        live.retain_mut(|p| {
            // Several small steps, so fast shots cannot skip over a fighter or a block.
            let distance = p.vx.hypot(p.vy) * TICK;
            let steps = (distance / 0.3).ceil().max(1.0) as i32;
            for _ in 0..steps {
                let (x, y) = (p.x + p.vx * TICK / steps as f32, p.y + p.vy * TICK / steps as f32);
                p.left -= distance / steps as f32;
                let cell = Cell::at(x, y, p.z);
                let wall = !(0.0..W as f32).contains(&x) || !(0.0..H as f32).contains(&y) || self.world.wall(cell) > 0;
                if !wall {
                    p.x = x;
                    p.y = y;
                }
                if p.radius > 0.0 {
                    if wall || p.left <= 0.0 {
                        self.explode((p.x, p.y, p.z), p.radius, p.power, p.block_damage, p.stun, p.side, p.owner);
                        return false;
                    }
                    continue;
                }
                if wall {
                    self.damage_block(cell, p.block_damage);
                    return false;
                }
                let hit = self.fighters.iter().position(|f| {
                    f.alive() && f.side != p.side && f.z == p.z && (f.x - p.x).hypot(f.y - p.y) <= self.defs[f.kind].radius + 0.15
                });
                if let Some(j) = hit {
                    let shelter = if self.sheltered(&self.fighters[j]) { TRENCH_SHOTS } else { 1.0 };
                    self.hurt(j, p.power * shelter, p.owner, p.stun);
                    return false;
                }
                if p.left <= 0.0 {
                    return false;
                }
            }
            true
        });
        // Anything spawned while resolving hits stays too.
        live.append(&mut self.projectiles);
        self.projectiles = live;
    }

    /// Keep fighters from standing inside each other.
    fn separate(&mut self) {
        // shortcut: checks every pair, use a tile grid if the fighter cap grows well past 400.
        for i in 0..self.fighters.len() {
            for j in i + 1..self.fighters.len() {
                let (a, b) = (&self.fighters[i], &self.fighters[j]);
                if !a.alive() || !b.alive() || a.z != b.z {
                    continue;
                }
                let gap = self.defs[a.kind].radius + self.defs[b.kind].radius;
                let (dx, dy) = (b.x - a.x, b.y - a.y);
                if dx.abs() >= gap || dy.abs() >= gap {
                    continue;
                }
                let d = dx.hypot(dy);
                if d >= gap {
                    continue;
                }
                let (nx, ny) = if d > 0.001 { (dx / d, dy / d) } else { (1.0, 0.0) };
                let push = (gap - d) * 0.25;
                self.slide(i, -nx * push, -ny * push);
                self.slide(j, nx * push, ny * push);
            }
        }
    }

    /// Fighters on a floor that is gone drop down; fighters inside a new block step out.
    fn settle(&mut self) {
        for i in 0..self.fighters.len() {
            let f = &self.fighters[i];
            if !f.alive() || self.world.walkable(f.cell()) {
                continue;
            }
            let cell = f.cell();
            let below = (0..cell.z).rev().map(|z| Cell::new(cell.x, cell.y, z)).find(|c| self.world.walkable(*c));
            if let Some(c) = below {
                let floors = (cell.z - c.z) as f32;
                self.fighters[i].z = c.z;
                self.hurt(i, 8.0 * floors, 0, 0.0);
                continue;
            }
            let out = (1..6i32).find_map(|r| {
                (-r..=r)
                    .flat_map(|dy| (-r..=r).map(move |dx| Cell::new(cell.x + dx, cell.y + dy, cell.z)))
                    .find(|c| self.world.walkable(*c))
            });
            match out {
                Some(c) => {
                    let f = &mut self.fighters[i];
                    (f.x, f.y) = (c.x as f32 + 0.5, c.y as f32 + 0.5);
                }
                None => {
                    let hp = self.fighters[i].hp;
                    self.hurt(i, hp * 2.0, 0, 0.0);
                }
            }
        }
    }

    /// Advance one tick. Call `act` for the fighters due a decision first.
    pub fn step(&mut self) {
        self.refresh_paths();
        for i in 0..self.fighters.len() {
            let f = &mut self.fighters[i];
            f.prev = (f.x, f.y);
            f.moving = false;
            if !f.alive() {
                continue;
            }
            for c in &mut f.cooldowns {
                *c = (*c - TICK).max(0.0);
            }
            f.attacking = (f.attacking - TICK).max(0.0);
            f.hurt = (f.hurt - TICK).max(0.0);
            f.guard = (f.guard - TICK).max(0.0);
            f.chain_left = (f.chain_left - TICK).max(0.0);
            if f.stun > 0.0 {
                f.stun = (f.stun - TICK).max(0.0);
                if f.stun == 0.0 {
                    f.combo = 0;
                }
                continue;
            }
            if let Some(dash) = f.dash {
                self.dash_step(i, dash);
                continue;
            }
            self.try_move(i);
            if self.fighters[i].dash.is_some() {
                continue;
            }
            let (dx, dy, floor) = self.heading(i);
            if let Some(z) = floor {
                self.fighters[i].z = z;
                continue;
            }
            let length = dx.hypot(dy);
            if length < 0.02 {
                continue;
            }
            let f = &self.fighters[i];
            let mut speed = self.defs[f.kind].speed;
            if self.sheltered(f) {
                speed *= TRENCH_SPEED;
            }
            if f.attacking > 0.0 {
                speed *= 0.4;
            }
            let step = (speed * TICK).min(length);
            let (nx, ny) = (dx / length, dy / length);
            if self.slide(i, nx * step, ny * step) && self.fighters[i].prev == (self.fighters[i].x, self.fighters[i].y) {
                // Head on into a block: try going round it.
                self.slide(i, -ny * step, nx * step);
            }
            let f = &mut self.fighters[i];
            f.moving = true;
            if nx.abs() > 0.2 && f.attacking <= 0.0 {
                f.facing = nx.signum();
            }
        }
        self.separate();
        self.move_projectiles();
        self.settle();
        self.tick += 1;
    }

    /// True when fighter `i` should choose a new action this tick.
    pub fn due(&self, i: usize) -> bool {
        let f = &self.fighters[i];
        f.alive() && (self.tick + f.id as u64) % DECIDE_TICKS == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::brain;
    use crate::fighter::roster;
    use crate::world::{FLOOR_HP, WALL_HP};

    fn run(sim: &mut Sim, seconds: f32) {
        for _ in 0..(seconds / TICK) as u32 {
            for i in 0..sim.fighters.len() {
                if sim.due(i) {
                    let action = brain::scripted(sim, i);
                    sim.act(i, action);
                }
            }
            sim.step();
        }
    }

    /// Which way a fighter at (10.5, 10.5) walks to reach cover at (14, 10).
    fn cover_heading(sim: &mut Sim) -> (f32, f32, Option<i32>) {
        sim.fighters[0].action.movement = movement::COVER;
        sim.fighters[0].cover = Some(Cell::new(14, 10, 0));
        sim.heading(0)
    }

    #[test]
    fn the_way_to_cover_changes_when_a_wall_goes_up() {
        let mut sim = Sim::new(roster(), 1);
        sim.spawn(0, 0, 10.5, 10.5).unwrap();
        let open = cover_heading(&mut sim);
        for y in 5..16 {
            sim.world.build_wall(Cell::new(12, y, 0));
        }
        let walled = cover_heading(&mut sim);
        assert_ne!(open, walled, "the wall is in the way");
        let mut fresh = Sim::new(roster(), 1);
        fresh.world = sim.world.clone();
        fresh.spawn(0, 0, 10.5, 10.5).unwrap();
        assert_eq!(walled, cover_heading(&mut fresh), "a remembered path must not outlive the wall");
    }

    #[test]
    fn remembered_paths_to_cover_stay_few() {
        let mut sim = Sim::new(roster(), 1);
        sim.spawn(0, 0, 10.5, 10.5).unwrap();
        sim.fighters[0].action.movement = movement::COVER;
        for x in 0..40 {
            sim.fighters[0].cover = Some(Cell::new(x, 3, 0));
            sim.heading(0);
        }
        assert!(sim.cover_fields.borrow().1.len() <= COVER_PATHS);
    }

    fn duel(a: usize, b: usize, seed: u64) -> Sim {
        let mut sim = Sim::new(roster(), seed);
        sim.spawn(a, 0, 10.5, 10.5).unwrap();
        sim.spawn(b, 1, 24.5, 10.5).unwrap();
        run(&mut sim, 60.0);
        sim
    }

    #[test]
    fn a_duel_ends_with_one_side_standing() {
        let sim = duel(0, 0, 1);
        let sides = sim.sides();
        assert_eq!(sides[0] + sides[1], 1, "{sides:?}");
    }

    #[test]
    fn same_seed_same_fight() {
        let (a, b) = (duel(2, 5, 7), duel(2, 5, 7));
        for (x, y) in a.fighters.iter().zip(&b.fighters) {
            assert_eq!((x.x, x.y, x.hp), (y.x, y.y, y.hp));
        }
    }

    #[test]
    fn healer_restores_an_ally() {
        let mut sim = Sim::new(roster(), 1);
        sim.spawn(6, 0, 10.5, 10.5).unwrap();
        sim.spawn(0, 0, 12.5, 10.5).unwrap();
        sim.fighters[1].hp = 20.0;
        run(&mut sim, 3.0);
        assert!(sim.fighters[1].hp > 20.0);
        assert!(sim.fighters[0].tally.healed > 0.0);
    }

    #[test]
    fn a_wall_stops_an_arrow() {
        let mut sim = Sim::new(roster(), 1);
        sim.spawn(2, 0, 5.5, 5.5).unwrap();
        sim.spawn(0, 1, 11.5, 5.5).unwrap();
        for y in 0..12 {
            sim.world.set_wall(Cell::new(8, y, 0), WALL_HP);
        }
        let arrow = sim.defs[2].basic.clone();
        sim.shoot(0, (11.5, 5.5), &arrow);
        for _ in 0..60 {
            sim.step();
        }
        assert_eq!(sim.fighters[1].hp, sim.defs[0].hp);
        assert!(sim.projectiles.is_empty());
        assert_eq!(sim.world.wall(Cell::new(8, 5, 0)), WALL_HP);
    }

    #[test]
    fn a_bomb_breaks_a_hole() {
        let mut sim = Sim::new(roster(), 1);
        for y in 0..12 {
            sim.world.set_wall(Cell::new(8, y, 0), WALL_HP);
        }
        sim.explode((7.5, 5.5, 0), 1.7, 26.0, 12, 0.5, 0, 0);
        assert_eq!(sim.world.wall(Cell::new(8, 5, 0)), 0);
        assert!(sim.events.iter().any(|e| e.kind == EventKind::Break));
    }

    #[test]
    fn a_swordsman_climbs_a_tower_to_reach_an_enemy() {
        let mut sim = Sim::new(roster(), 3);
        assert!(crate::maps::stamp(&mut sim.world, 1, 10, 10));
        sim.spawn(0, 0, 3.5, 3.5).unwrap();
        sim.spawn(0, 1, 12.5, 12.5).unwrap();
        sim.fighters[1].z = 3;
        // The one on top stands still.
        for _ in 0..(20.0 / TICK) as u32 {
            if sim.due(0) {
                let action = brain::scripted(&sim, 0);
                sim.act(0, action);
            }
            sim.step();
        }
        assert_eq!(sim.fighters[0].z, 3, "never reached the top");
        assert!(sim.fighters[1].hp < sim.defs[0].hp, "never landed a hit");
    }

    #[test]
    fn breaking_a_floor_drops_the_fighter_on_it() {
        let mut sim = Sim::new(roster(), 1);
        assert!(crate::maps::stamp(&mut sim.world, 2, 10, 10));
        sim.spawn(0, 0, 11.5, 11.5).unwrap();
        sim.fighters[0].z = 1;
        let hp = sim.fighters[0].hp;
        sim.damage_block(Cell::new(11, 11, 1), FLOOR_HP);
        sim.step();
        assert_eq!(sim.fighters[0].z, 0);
        assert!(sim.fighters[0].hp < hp, "a fall should hurt");
    }

    #[test]
    fn fighters_walk_through_a_hole_in_a_wall() {
        let mut sim = Sim::new(roster(), 1);
        for y in 0..H {
            sim.world.set_wall(Cell::new(12, y, 0), WALL_HP);
        }
        sim.damage_block(Cell::new(12, 10, 0), WALL_HP);
        sim.spawn(0, 0, 9.5, 10.5).unwrap();
        sim.spawn(0, 1, 15.5, 10.5).unwrap();
        run(&mut sim, 20.0);
        assert!(sim.sides().iter().filter(|n| **n > 0).count() == 1, "they never met");
    }

    fn scripted_move(kind: MoveKind, source: &str) -> Sim {
        let mut defs = roster();
        let m = &mut defs[0].moves[0];
        (m.kind, m.range, m.power, m.script) = (kind, 8.0, 20.0, Some(source.into()));
        defs[0].moves.truncate(1);
        let mut sim = Sim::new(defs, 1);
        sim.spawn(0, 0, 10.5, 10.5).unwrap();
        sim.spawn(1, 1, 12.5, 10.5).unwrap();
        sim.act(0, Action { movement: movement::STAY, slot: 1, target: target::NEAREST });
        sim.step();
        sim
    }

    #[test]
    fn a_script_cannot_exceed_what_its_move_declares() {
        let sim = scripted_move(MoveKind::Melee, "return function() for i = 1, 16 do hit(1000) heal(1000) end end");
        let lost = sim.defs[1].hp - sim.fighters[1].hp;
        assert!((lost - 20.0 * (1.0 - sim.defs[1].armor)).abs() < 0.01, "lost {lost}");
        assert_eq!(sim.fighters[0].tally.healed, 0.0);
        let sim = scripted_move(MoveKind::Melee, "return function() hit(0/0) hit(-50) end");
        assert_eq!(sim.fighters[1].hp, sim.defs[1].hp);
    }

    #[test]
    fn a_failing_script_switches_its_move_off() {
        let sim = scripted_move(MoveKind::Melee, "return function() while true do end end");
        assert!(sim.defs[0].moves[0].broken.get().unwrap().contains("too long"));
        assert_eq!(sim.usable(0) & 0b10, 0, "the broken skill is off");
    }

    /// A swordsman on each side, within arm's reach.
    fn face_off() -> Sim {
        let mut sim = Sim::new(roster(), 1);
        sim.spawn(0, 0, 10.5, 10.5).unwrap();
        sim.spawn(0, 1, 11.5, 10.5).unwrap();
        sim
    }

    fn use_slot(sim: &mut Sim, i: usize, slot: usize) {
        sim.act(i, Action { movement: movement::STAY, slot: slot as u8 + 1, target: target::NEAREST });
        sim.step();
        sim.act(i, Action::default());
    }

    #[test]
    fn a_stunned_fighter_can_neither_move_nor_hit() {
        let mut sim = face_off();
        let id = sim.fighters[0].id;
        sim.hurt(1, 1.0, id, 0.5);
        sim.act(1, Action { movement: movement::RETREAT, slot: BASIC as u8 + 1, target: target::NEAREST });
        let at = sim.fighters[1].x;
        sim.step();
        assert_eq!(sim.fighters[0].hp, sim.defs[0].hp);
        assert!((sim.fighters[1].x - at).abs() < 0.2, "only the push from standing too close");
        run(&mut sim, 1.0);
        assert!(sim.fighters[0].hp < sim.defs[0].hp, "free again afterwards");
    }

    #[test]
    fn combos_cannot_lock_a_fighter() {
        let mut sim = face_off();
        let mut stuns = Vec::new();
        for _ in 0..COMBO_LIMIT {
            sim.fighters[1].stun = 0.0;
            sim.hurt(1, 1.0, 0, 1.0);
            stuns.push(sim.fighters[1].stun);
        }
        assert!(stuns[..4].windows(2).all(|w| w[1] < w[0]), "each hit stuns less: {stuns:?}");
        assert_eq!(stuns[4], 0.0, "the fifth frees the victim");
        sim.hurt(1, 1.0, 0, 1.0);
        assert_eq!(sim.fighters[1].stun, 0.0, "guarded");
        run(&mut sim, GUARD + 0.1);
        sim.hurt(1, 1.0, 0, 1.0);
        assert!(sim.fighters[1].stun > 0.0, "and the guard wears off");
    }

    #[test]
    fn a_hit_cancels_a_charge() {
        let mut sim = face_off();
        sim.fighters[1].x = 14.0;
        use_slot(&mut sim, 0, 0);
        assert!(sim.fighters[0].dash.is_some());
        sim.hurt(0, 1.0, 0, 0.4);
        assert!(sim.fighters[0].dash.is_none());
    }

    #[test]
    fn the_third_basic_attack_hits_harder() {
        let mut sim = face_off();
        let mut hits = Vec::new();
        for _ in 0..4 {
            let before = sim.fighters[1].hp;
            use_slot(&mut sim, 0, BASIC);
            hits.push(before - sim.fighters[1].hp);
            sim.fighters[0].cooldowns = [0.0; SLOTS];
            sim.fighters[1].x = sim.fighters[0].x + 1.0;
        }
        assert!(hits[0] > 0.0 && hits[1] == hits[0] && hits[3] == hits[0], "{hits:?}");
        assert!((hits[2] - hits[0] * FINISHER).abs() < 0.01, "{hits:?}");
    }

    #[test]
    fn the_special_needs_a_full_meter_and_empties_it() {
        let mut sim = face_off();
        let bit = 1 << (SPECIAL + 1);
        assert_eq!(sim.usable(0) & bit, 0);
        use_slot(&mut sim, 0, SPECIAL);
        assert_eq!(sim.fighters[1].hp, sim.defs[0].hp, "not charged yet");
        use_slot(&mut sim, 0, BASIC);
        assert!(sim.fighters[0].meter > 0.0 && sim.fighters[1].meter > 0.0, "both sides charge");
        sim.fighters[0].meter = 1.0;
        assert_eq!(sim.usable(0) & bit, bit);
        let before = sim.fighters[1].hp;
        use_slot(&mut sim, 0, SPECIAL);
        assert!(sim.fighters[1].hp < before);
        assert!(sim.events.iter().any(|e| e.kind == EventKind::Special));
        assert!(sim.fighters[0].meter < 1.0);
    }

    #[test]
    fn every_built_in_move_can_be_used() {
        for (kind, def) in roster().iter().enumerate() {
            for (slot, m) in def.all_moves() {
                let mut sim = Sim::new(roster(), 1);
                sim.spawn(kind, 0, 10.5, 10.5).unwrap();
                // Builders need room between themselves and the enemy.
                sim.spawn(1, u8::from(!m.heals()), if m.builds() { 15.5 } else { 11.5 }, 10.5).unwrap();
                sim.fighters[1].hp = 40.0;
                sim.fighters[0].meter = 1.0;
                use_slot(&mut sim, 0, slot);
                for _ in 0..45 {
                    sim.step();
                }
                let changed = (sim.fighters.len() > 1 && sim.fighters[1].hp != 40.0) || sim.sides()[1] == 0 && !m.heals();
                assert!(changed || sim.world.built() > 0, "{}: {} did nothing", def.name, m.name);
            }
        }
    }

    fn builder(kind: usize, enemy_x: f32) -> Sim {
        let mut sim = Sim::new(roster(), 1);
        sim.spawn(kind, 0, 10.5, 10.5).unwrap();
        sim.spawn(0, 1, enemy_x, 10.5).unwrap();
        sim
    }

    #[test]
    fn a_barricade_goes_up_between_builder_and_enemy() {
        let mut sim = builder(1, 15.5);
        use_slot(&mut sim, 0, 2);
        assert_eq!(sim.world.built(), 2);
        assert!(!sim.world.line_of_sight(sim.fighters[0].pos(), sim.fighters[1].pos()));
        assert_eq!(sim.fighters[0].builds_left, BUILD_USES - 1);
        sim.clear();
        assert_eq!(sim.world.built(), 0);
    }

    #[test]
    fn a_barricade_waits_for_the_enemy_to_come_near() {
        // Thrown up early it only stands in the builder's own way. A trench has no such trouble.
        assert_eq!(builder(1, 18.5).usable(0) >> 3 & 1, 0);
        assert_eq!(builder(3, 18.5).usable(0) >> 3 & 1, 1);
    }

    #[test]
    fn a_wall_never_closes_on_a_fighter() {
        let mut sim = builder(1, 15.5);
        sim.spawn(0, 0, 12.5, 10.5).unwrap();
        use_slot(&mut sim, 0, 2);
        assert_eq!(sim.world.wall(Cell::new(12, 10, 0)), 0, "someone stands there");
        assert!(sim.world.wall(Cell::new(12, 11, 0)) > 0);
    }

    #[test]
    fn with_room_for_one_tile_one_is_built_and_the_use_is_spent() {
        let mut sim = builder(1, 15.5);
        sim.world.set_water(12, 11, true);
        use_slot(&mut sim, 0, 2);
        assert_eq!((sim.world.built(), sim.fighters[0].builds_left), (1, BUILD_USES - 1));
    }

    #[test]
    fn building_is_for_the_ground_floor_and_never_replaces_a_block() {
        let mut sim = builder(1, 15.5);
        sim.fighters[0].z = 1;
        assert_eq!(sim.usable(0) >> 3 & 1, 0);
        sim.fighters[0].z = 0;
        sim.world.set_wall(Cell::new(12, 11, 0), crate::world::WALL_HP);
        use_slot(&mut sim, 0, 2);
        assert_eq!((sim.world.built(), sim.world.wall(Cell::new(12, 11, 0))), (1, crate::world::WALL_HP));
    }

    #[test]
    fn building_stops_after_its_uses() {
        let mut sim = builder(3, 17.5);
        assert_eq!(sim.usable(0) >> 3 & 1, 1);
        sim.fighters[0].builds_left = 0;
        assert_eq!(sim.usable(0) >> 3 & 1, 0);
    }

    #[test]
    fn a_build_with_nowhere_to_go_is_not_offered_and_costs_nothing() {
        let mut sim = builder(1, 15.5);
        for y in 8..=12 {
            for x in 11..=12 {
                sim.world.set_water(x, y, true);
            }
        }
        assert_eq!(sim.usable(0) >> 3 & 1, 0);
        use_slot(&mut sim, 0, 2);
        assert_eq!((sim.fighters[0].cooldowns[2], sim.fighters[0].builds_left), (0.0, BUILD_USES));
    }

    #[test]
    fn a_trench_softens_shots_but_not_explosions() {
        let lost = |trench: bool, kind: usize, slot: usize| {
            let mut sim = Sim::new(roster(), 1);
            sim.spawn(kind, 0, 10.5, 10.5).unwrap();
            sim.spawn(0, 1, 14.5, 10.5).unwrap();
            if trench {
                sim.world.dig(Cell::new(14, 10, 0));
            }
            let before = sim.fighters[1].hp;
            use_slot(&mut sim, 0, slot);
            for _ in 0..30 {
                sim.step();
            }
            before - sim.fighters[1].hp
        };
        let open = lost(false, 2, BASIC);
        assert!(open > 0.0);
        assert!((lost(true, 2, BASIC) - open * 0.4).abs() < 0.01, "arrow");
        assert!(lost(false, 7, 0) > 0.0);
        assert_eq!(lost(true, 7, 0), lost(false, 7, 0), "bomb");
    }

    #[test]
    fn walls_between_the_sides_do_not_stall_a_fight() {
        let mut sim = builder(0, 17.5);
        for y in 0..H {
            sim.world.build_wall(Cell::new(14, y, 0));
        }
        run(&mut sim, 40.0);
        assert!(sim.sides().iter().sum::<usize>() < 2 || sim.fighters.iter().any(|f| f.hp < sim.defs[f.kind].hp), "they got through");
    }

    #[test]
    fn spawning_rejects_bad_places_and_caps_the_crowd() {
        let mut sim = Sim::new(roster(), 1);
        sim.world.set_water(1, 1, true);
        assert!(sim.spawn(0, 0, 1.5, 1.5).is_none());
        assert!(sim.spawn(0, 0, -3.0, 1.5).is_none());
        assert!(sim.spawn(0, 0, f32::NAN, 1.5).is_none());
        assert!(sim.spawn(99, 0, 2.5, 1.5).is_none());
        assert!(sim.spawn(0, 9, 2.5, 1.5).is_none());
        for _ in 0..MAX_FIGHTERS {
            assert!(sim.spawn(0, 0, 20.5, 20.5).is_some());
        }
        assert!(sim.spawn(0, 0, 20.5, 20.5).is_none());
    }

    /// Run with: cargo test --release bench_ticks -- --ignored --nocapture
    #[test]
    #[ignore]
    fn bench_ticks() {
        let mut ticks = 0;
        let start = std::time::Instant::now();
        let mut seed = 0;
        while start.elapsed().as_secs_f32() < 3.0 {
            let mut sim = Sim::new(roster(), seed);
            for k in 0..8 {
                sim.spawn(k, 0, 10.5, 6.5 + k as f32 * 2.0);
                sim.spawn(k, 1, 30.5, 6.5 + k as f32 * 2.0);
            }
            run(&mut sim, 20.0);
            ticks += sim.tick;
            seed += 1;
        }
        println!("8v8 ticks/second: {:.0}", ticks as f32 / start.elapsed().as_secs_f32());
    }
}
