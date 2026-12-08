//! Fighters are data: stats, a basic attack, up to four skills and a special. Built-in and
//! player-made ones use the same shape.

use std::sync::{Arc, OnceLock};

use serde::{Deserialize, Serialize};

/// Most skills a fighter can have.
pub const SKILLS: usize = 4;
/// Where the basic attack and the special sit among a fighter's moves, after the skills.
pub const BASIC: usize = SKILLS;
pub const SPECIAL: usize = SKILLS + 1;
pub const SLOTS: usize = SKILLS + 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MoveKind {
    Melee,
    Projectile,
    Heal,
    Explosion,
    Dash,
    /// Hits everyone around the user.
    Burst,
    /// Throws up a short wall facing the enemy.
    Wall,
    /// Digs a trench to stand in.
    Trench,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Look {
    #[default]
    Arrow,
    Shot,
    Shuriken,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Move {
    pub name: String,
    pub kind: MoveKind,
    pub range: f32,
    pub cooldown: f32,
    /// Damage dealt, or health restored.
    pub power: f32,
    #[serde(default)]
    pub radius: f32,
    #[serde(default)]
    pub block_damage: u8,
    /// Seconds a hit leaves its victim unable to move or act.
    #[serde(default = "default_stun")]
    pub stun: f32,
    /// Projectiles fired at once, in a fan.
    #[serde(default = "one")]
    pub count: u8,
    #[serde(default)]
    pub look: Look,
    /// Luau source that carries the move out within the limits above.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub script: Option<String>,
    /// Why the script was switched off. Shared by every copy of this move.
    #[serde(skip)]
    pub broken: Arc<OnceLock<String>>,
}

impl Move {
    pub fn heals(&self) -> bool {
        self.kind == MoveKind::Heal
    }

    /// Changes the map instead of touching anyone.
    pub fn builds(&self) -> bool {
        matches!(self.kind, MoveKind::Wall | MoveKind::Trench)
    }

    /// How far from the user the move can touch someone.
    pub fn reach(&self) -> f32 {
        // Bursts and area heals happen around the user, so their radius is their reach.
        if self.kind == MoveKind::Burst || (self.heals() && self.radius > 0.0) { self.radius } else { self.range }
    }
}

fn default_stun() -> f32 {
    0.35
}

fn one() -> u8 {
    1
}

/// What a character gets when its folder names no basic attack.
fn default_basic() -> Move {
    Move { stun: 0.3, ..mv("Punch", MoveKind::Melee, 1.1, 0.6, 6.0, 1) }
}

/// What a character gets when its folder names no special.
fn default_special() -> Move {
    Move { radius: 2.0, stun: 0.8, ..mv("Burst", MoveKind::Burst, 2.0, 9.0, 28.0, 3) }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FighterDef {
    pub name: String,
    pub hp: f32,
    /// Tiles per second.
    pub speed: f32,
    #[serde(default = "default_radius")]
    pub radius: f32,
    /// Fraction of incoming damage ignored.
    #[serde(default)]
    pub armor: f32,
    /// Row of the sprite atlas.
    #[serde(default, skip)]
    pub row: u32,
    #[serde(default = "default_basic")]
    pub basic: Move,
    /// The skills.
    pub moves: Vec<Move>,
    #[serde(default = "default_special")]
    pub special: Move,
}

fn default_radius() -> f32 {
    0.35
}

/// Bounds a value, treating NaN and infinities as the lower bound.
fn limit(value: f32, low: f32, high: f32) -> f32 {
    if value.is_finite() { value.clamp(low, high) } else { low }
}

impl FighterDef {
    /// The move in a slot: skills first, then the basic attack and the special.
    pub fn slot(&self, slot: usize) -> Option<&Move> {
        match slot {
            BASIC => Some(&self.basic),
            SPECIAL => Some(&self.special),
            _ if slot < SKILLS => self.moves.get(slot),
            _ => None,
        }
    }

    /// Every move with its slot.
    pub fn all_moves(&self) -> impl Iterator<Item = (usize, &Move)> {
        (0..SLOTS).filter_map(|s| self.slot(s).map(|m| (s, m)))
    }

    pub fn all_moves_mut(&mut self) -> impl Iterator<Item = &mut Move> {
        std::iter::once(&mut self.basic).chain(&mut self.moves).chain(std::iter::once(&mut self.special))
    }

    /// Force every number into the range the game allows. Applied to anything a player made.
    pub fn sanitize(&mut self) -> Result<(), String> {
        self.name = self.name.chars().filter(|c| !c.is_control()).take(32).collect::<String>().trim().to_string();
        if self.name.is_empty() {
            return Err("a character needs a name".into());
        }
        if self.moves.is_empty() || self.moves.len() > SKILLS {
            return Err(format!("a character needs 1 to {SKILLS} skills, found {}", self.moves.len()));
        }
        if self.basic.builds() {
            return Err("the basic attack cannot build".into());
        }
        self.hp = limit(self.hp, 10.0, 400.0);
        self.speed = limit(self.speed, 0.5, 7.0);
        self.radius = limit(self.radius, 0.2, 0.6);
        self.armor = limit(self.armor, 0.0, 0.5);
        for m in self.all_moves_mut() {
            m.name = m.name.chars().filter(|c| !c.is_control()).take(32).collect();
            m.range = limit(m.range, 0.5, 14.0);
            m.cooldown = limit(m.cooldown, 0.3, 20.0);
            m.power = limit(m.power, 0.0, 60.0);
            m.radius = limit(m.radius, 0.0, 4.0);
            m.block_damage = m.block_damage.min(12);
            m.stun = limit(m.stun, 0.0, 1.2);
            m.count = m.count.clamp(1, 12);
            // A fan shares a ceiling, or twelve shots would hit like twelve moves.
            if m.count > 1 {
                m.power = m.power.min(120.0 / m.count as f32);
            }
            // The game places what is built, so there is nothing for these numbers or a script to do.
            if m.builds() {
                (m.power, m.stun, m.count, m.script) = (0.0, 0.0, 1, None);
            }
        }
        Ok(())
    }
}

fn mv(name: &str, kind: MoveKind, range: f32, cooldown: f32, power: f32, block_damage: u8) -> Move {
    Move {
        name: name.into(),
        kind,
        range,
        cooldown,
        power,
        radius: 0.0,
        block_damage,
        stun: default_stun(),
        count: 1,
        look: Look::Arrow,
        script: None,
        broken: Default::default(),
    }
}

/// The eight built-in fighters, in atlas row order.
pub fn roster() -> Vec<FighterDef> {
    use MoveKind::*;
    let def = |row: u32, name: &str, hp: f32, speed: f32, radius: f32, armor: f32, basic: Move, moves: Vec<Move>, special: Move| {
        FighterDef { name: name.into(), hp, speed, radius, armor, row, basic, moves, special }
    };
    // A move with its stun; a burst or area heal with its radius.
    let stun = |stun: f32, m: Move| Move { stun, ..m };
    let around = |name: &str, kind: MoveKind, radius: f32, cooldown: f32, power: f32, block_damage: u8, stun: f32| Move {
        radius,
        stun,
        ..mv(name, kind, radius, cooldown, power, block_damage)
    };
    let arrow = |m: Move| Move { look: Look::Arrow, ..m };
    let shot = |m: Move| Move { look: Look::Shot, ..m };
    let star = |m: Move| Move { look: Look::Shuriken, ..m };
    vec![
        def(
            0, "Swordsman", 115.0, 3.2, 0.35, 0.1,
            stun(0.3, mv("Slash", Melee, 1.2, 0.5, 11.0, 2)),
            vec![
                stun(0.45, mv("Lunge", Dash, 3.5, 4.0, 15.0, 2)),
                stun(0.8, mv("Rising cut", Melee, 1.3, 5.0, 18.0, 2)),
            ],
            around("Whirlwind", Burst, 2.2, 8.0, 34.0, 3, 0.8),
        ),
        def(
            1, "Spear & Shield", 130.0, 2.7, 0.4, 0.3,
            stun(0.3, mv("Thrust", Melee, 2.1, 0.6, 9.5, 1)),
            vec![
                stun(0.8, mv("Shield bash", Melee, 1.1, 3.0, 9.0, 2)),
                around("Sweep", Burst, 2.2, 6.0, 14.0, 1, 0.4),
                stun(0.0, mv("Barricade", Wall, 10.0, 8.0, 0.0, 0)),
            ],
            stun(1.0, mv("Phalanx rush", Dash, 6.0, 8.0, 38.0, 8)),
        ),
        def(
            2, "Archer", 70.0, 3.1, 0.35, 0.0,
            stun(0.25, arrow(mv("Arrow", Projectile, 9.5, 0.9, 10.0, 0))),
            vec![
                stun(0.4, mv("Knife", Melee, 1.0, 1.5, 8.0, 1)),
                stun(1.0, arrow(mv("Pinning shot", Projectile, 9.0, 6.0, 12.0, 0))),
            ],
            Move { count: 7, ..stun(0.4, arrow(mv("Volley", Projectile, 9.5, 8.0, 10.0, 0))) },
        ),
        def(
            3, "Musketeer", 72.0, 2.7, 0.35, 0.0,
            stun(0.3, mv("Bayonet", Melee, 1.4, 0.6, 6.0, 1)),
            vec![
                stun(0.6, shot(mv("Musket", Projectile, 11.0, 3.6, 42.0, 4))),
                Move { count: 5, ..stun(0.4, shot(mv("Buckshot", Projectile, 4.0, 6.0, 7.0, 1))) },
                stun(0.0, mv("Dig in", Trench, 10.0, 8.0, 0.0, 0)),
            ],
            stun(1.0, shot(mv("Deadeye", Projectile, 14.0, 10.0, 48.0, 12))),
        ),
        def(
            4, "Cavalry", 155.0, 4.6, 0.55, 0.1,
            stun(0.3, mv("Sabre", Melee, 1.4, 0.65, 9.0, 2)),
            vec![
                stun(0.7, mv("Charge", Dash, 6.5, 5.0, 30.0, 6)),
                around("Trample", Burst, 1.7, 6.0, 14.0, 2, 0.5),
            ],
            stun(1.0, mv("Stampede", Dash, 11.0, 10.0, 48.0, 12)),
        ),
        def(
            5, "Ninja", 85.0, 4.4, 0.32, 0.0,
            stun(0.25, mv("Strike", Melee, 1.0, 0.4, 9.0, 1)),
            vec![
                stun(0.2, star(mv("Shuriken", Projectile, 5.5, 1.0, 8.0, 0))),
                stun(0.4, mv("Flicker", Dash, 4.0, 4.0, 10.0, 0)),
                around("Smoke bomb", Burst, 2.0, 9.0, 4.0, 0, 1.0),
            ],
            Move { count: 12, ..stun(0.3, star(mv("Thousand blades", Projectile, 6.0, 9.0, 6.0, 0))) },
        ),
        def(
            6, "Healer", 75.0, 3.0, 0.35, 0.0,
            stun(0.3, mv("Staff", Melee, 1.2, 0.6, 4.5, 1)),
            vec![
                mv("Mend", Heal, 6.0, 1.6, 20.0, 0),
                around("Ward", Burst, 2.2, 8.0, 6.0, 0, 0.8),
            ],
            around("Sanctuary", Heal, 4.0, 12.0, 35.0, 0, 0.0),
        ),
        def(
            7, "Bomber", 85.0, 2.8, 0.38, 0.0,
            stun(0.3, mv("Kick", Melee, 1.0, 0.6, 4.0, 1)),
            vec![
                Move { radius: 1.7, ..stun(0.6, mv("Bomb", Explosion, 6.5, 3.0, 26.0, 12)) },
                Move { radius: 1.0, ..stun(0.8, mv("Firecracker", Explosion, 4.5, 4.0, 10.0, 2)) },
            ],
            Move { radius: 3.0, ..stun(1.0, mv("The big one", Explosion, 7.0, 12.0, 55.0, 12)) },
        ),
    ]
}

/// Where each move of a v0.1.0 fighter sits now, so what it learned about them follows them.
/// Anything not built in kept its moves in the skill slots.
pub fn v1_slots(name: &str) -> &'static [usize] {
    match name {
        "Swordsman" | "Spear & Shield" | "Archer" => &[BASIC, 0],
        "Musketeer" | "Cavalry" | "Healer" | "Bomber" => &[0, BASIC],
        "Ninja" => &[0, BASIC, 1],
        _ => &[0, 1, 2, 3],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn eight_fighters_within_the_limits() {
        let roster = roster();
        assert_eq!(roster.len(), 8);
        for (i, def) in roster.iter().enumerate() {
            assert_eq!(def.row as usize, i);
            let mut clean = def.clone();
            clean.sanitize().unwrap();
            assert_eq!(serde_json::to_string(&clean).unwrap(), serde_json::to_string(def).unwrap(), "{}", def.name);
        }
    }

    #[test]
    fn sanitize_bounds_hostile_numbers() {
        let mut def = roster().remove(0);
        def.hp = f32::INFINITY;
        def.speed = f32::NAN;
        def.moves[0].power = 1e30;
        def.sanitize().unwrap();
        assert_eq!((def.hp, def.speed, def.moves[0].power), (10.0, 0.5, 60.0));
        def.moves.clear();
        assert!(def.sanitize().is_err());
    }

    #[test]
    fn build_moves_take_no_script_and_cannot_be_the_basic_attack() {
        let mut def = roster().remove(1);
        def.moves[2].script = Some("return 1".into());
        def.moves[2].power = 40.0;
        def.sanitize().unwrap();
        assert_eq!((def.moves[2].script.clone(), def.moves[2].power), (None, 0.0));
        def.basic = def.moves[2].clone();
        assert!(def.sanitize().is_err());
    }
}
