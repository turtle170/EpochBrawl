//! Fighters are data: stats and up to four moves. Built-in and player-made ones use the same shape.

use std::sync::{Arc, OnceLock};

use serde::{Deserialize, Serialize};

pub const SLOTS: usize = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MoveKind {
    Melee,
    Projectile,
    Heal,
    Explosion,
    Dash,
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
    pub moves: Vec<Move>,
}

fn default_radius() -> f32 {
    0.35
}

/// Bounds a value, treating NaN and infinities as the lower bound.
fn limit(value: f32, low: f32, high: f32) -> f32 {
    if value.is_finite() { value.clamp(low, high) } else { low }
}

impl FighterDef {
    /// Force every number into the range the game allows. Applied to anything a player made.
    pub fn sanitize(&mut self) -> Result<(), String> {
        self.name = self.name.chars().filter(|c| !c.is_control()).take(32).collect::<String>().trim().to_string();
        if self.name.is_empty() {
            return Err("a character needs a name".into());
        }
        if self.moves.is_empty() || self.moves.len() > SLOTS {
            return Err(format!("a character needs 1 to {SLOTS} moves, found {}", self.moves.len()));
        }
        self.hp = limit(self.hp, 10.0, 400.0);
        self.speed = limit(self.speed, 0.5, 7.0);
        self.radius = limit(self.radius, 0.2, 0.6);
        self.armor = limit(self.armor, 0.0, 0.5);
        for m in &mut self.moves {
            m.name = m.name.chars().filter(|c| !c.is_control()).take(32).collect();
            m.range = limit(m.range, 0.5, 14.0);
            m.cooldown = limit(m.cooldown, 0.3, 20.0);
            m.power = limit(m.power, 0.0, 60.0);
            m.radius = limit(m.radius, 0.0, 3.0);
            m.block_damage = m.block_damage.min(12);
        }
        Ok(())
    }
}

fn mv(name: &str, kind: MoveKind, range: f32, cooldown: f32, power: f32, block_damage: u8) -> Move {
    Move { name: name.into(), kind, range, cooldown, power, radius: 0.0, block_damage, look: Look::Arrow, script: None, broken: Default::default() }
}

/// The eight built-in fighters, in atlas row order.
pub fn roster() -> Vec<FighterDef> {
    use MoveKind::*;
    let def = |row: u32, name: &str, hp: f32, speed: f32, radius: f32, armor: f32, moves: Vec<Move>| FighterDef {
        name: name.into(),
        hp,
        speed,
        radius,
        armor,
        row,
        moves,
    };
    vec![
        def(0, "Swordsman", 115.0, 3.2, 0.35, 0.1, vec![
            mv("Slash", Melee, 1.2, 0.8, 17.0, 2),
            mv("Lunge", Dash, 3.5, 4.0, 15.0, 2),
        ]),
        def(1, "Spear & Shield", 130.0, 2.7, 0.4, 0.3, vec![
            mv("Thrust", Melee, 2.1, 1.0, 15.0, 1),
            mv("Shield bash", Melee, 1.1, 3.0, 9.0, 2),
        ]),
        def(2, "Archer", 70.0, 3.1, 0.35, 0.0, vec![
            mv("Arrow", Projectile, 9.5, 1.4, 15.0, 0),
            mv("Knife", Melee, 1.0, 1.0, 8.0, 1),
        ]),
        def(3, "Musketeer", 80.0, 2.7, 0.35, 0.0, vec![
            Move { look: Look::Shot, ..mv("Musket", Projectile, 11.0, 3.6, 42.0, 4) },
            mv("Bayonet", Melee, 1.4, 1.2, 11.0, 1),
        ]),
        def(4, "Cavalry", 155.0, 4.6, 0.55, 0.1, vec![
            mv("Charge", Dash, 6.5, 5.0, 30.0, 6),
            mv("Sabre", Melee, 1.4, 1.1, 14.0, 2),
        ]),
        def(5, "Ninja", 70.0, 4.4, 0.32, 0.0, vec![
            Move { look: Look::Shuriken, ..mv("Shuriken", Projectile, 5.5, 1.0, 8.0, 0) },
            mv("Strike", Melee, 1.0, 0.5, 11.0, 1),
            mv("Flicker", Dash, 4.0, 4.0, 10.0, 0),
        ]),
        def(6, "Healer", 75.0, 3.0, 0.35, 0.0, vec![
            mv("Mend", Heal, 6.0, 1.6, 20.0, 0),
            mv("Staff", Melee, 1.2, 1.0, 7.0, 1),
        ]),
        def(7, "Bomber", 85.0, 2.8, 0.38, 0.0, vec![
            Move { radius: 1.7, ..mv("Bomb", Explosion, 6.5, 3.0, 26.0, 12) },
            mv("Kick", Melee, 1.0, 1.2, 7.0, 1),
        ]),
    ]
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
}
