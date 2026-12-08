//! What a brain sees, and the fixed scripted brain used before learning and as the skill benchmark.
//! Changing the layout makes stored brains unreadable unless `ppo::Net::from_v1` learns to map them.

use crate::fighter::{MoveKind, SLOTS, SPECIAL};
use crate::sim::{movement, target, Action, Fighter, Sim};
use crate::world::{Cell, LEVELS};

/// Numbers describing one move.
pub const PER_SLOT: usize = 10;
/// Self (9), the moves, 3 enemies, 2 allies, the walls around, then stun and meter.
pub const OBS: usize = 9 + SLOTS * PER_SLOT + 3 * 7 + 2 * 5 + 16 + 7;

const COMPASS: [(f32, f32); 8] =
    [(1.0, 0.0), (0.7, 0.7), (0.0, 1.0), (-0.7, 0.7), (-1.0, 0.0), (-0.7, -0.7), (0.0, -1.0), (0.7, -0.7)];

/// Fill `out` with what fighter `i` sees and return its usable-move mask.
pub fn observe(sim: &Sim, i: usize, out: &mut [f32; OBS]) -> u8 {
    out.fill(0.0);
    let me = &sim.fighters[i];
    let def = &sim.defs[me.kind];
    let mask = sim.usable(i);
    let mut enemies: Vec<(f32, &Fighter)> = Vec::new();
    let mut allies: Vec<(f32, &Fighter)> = Vec::new();
    for (j, f) in sim.fighters.iter().enumerate() {
        if j == i || !f.alive() {
            continue;
        }
        let d = (f.x - me.x).hypot(f.y - me.y) + (f.z - me.z).abs() as f32 * 4.0;
        if f.side == me.side { allies.push((d, f)) } else { enemies.push((d, f)) }
    }
    enemies.sort_by(|a, b| a.0.total_cmp(&b.0));
    allies.sort_by(|a, b| a.0.total_cmp(&b.0));

    let mut at = 0;
    let mut put = |v: f32| {
        out[at] = v.clamp(-3.0, 3.0);
        at += 1;
    };
    let cell = me.cell();
    let covered = (me.z + 1..LEVELS).any(|z| sim.world.floor(Cell::new(cell.x, cell.y, z)) > 0);
    put(me.hp / def.hp);
    put(def.hp / 200.0);
    put(def.speed / 6.0);
    put(def.radius);
    put(me.z as f32 / 3.0);
    put(sim.world.ladder(cell) as u8 as f32);
    put((covered || sim.sheltered(me)) as u8 as f32);
    put(allies.len() as f32 / 20.0);
    put(enemies.len() as f32 / 20.0);

    for slot in 0..SLOTS {
        match def.slot(slot) {
            Some(m) => {
                put(1.0);
                put((mask >> (slot + 1) & 1) as f32);
                put(me.cooldowns[slot] / m.cooldown);
                put(m.reach() / 12.0);
                put(m.cooldown / 6.0);
                put(m.power / 60.0);
                put(m.radius / 4.0);
                put(!m.heals() as u8 as f32);
                put(m.heals() as u8 as f32);
                put((m.kind == MoveKind::Dash) as u8 as f32);
            }
            None => (0..PER_SLOT).for_each(|_| put(0.0)),
        }
    }

    for k in 0..3 {
        match enemies.get(k) {
            Some(&(_, f)) => {
                let (dx, dy) = (f.x - me.x, f.y - me.y);
                put(1.0);
                put(dx / 16.0);
                put(dy / 16.0);
                put(dx.hypot(dy) / 16.0);
                put(f.hp / sim.defs[f.kind].hp);
                put(sim.world.line_of_sight(me.pos(), f.pos()) as u8 as f32);
                put(sim.defs[f.kind].all_moves().map(|(_, m)| m.reach()).fold(0.0, f32::max) / 12.0);
            }
            None => (0..7).for_each(|_| put(0.0)),
        }
    }

    for k in 0..2 {
        match allies.get(k) {
            Some(&(_, f)) => {
                let (dx, dy) = (f.x - me.x, f.y - me.y);
                put(1.0);
                put(dx / 16.0);
                put(dy / 16.0);
                put(dx.hypot(dy) / 16.0);
                put(f.hp / sim.defs[f.kind].hp);
            }
            None => (0..5).for_each(|_| put(0.0)),
        }
    }

    for (dx, dy) in COMPASS {
        for reach in [1.0, 3.0] {
            let c = Cell::at(me.x + dx * reach, me.y + dy * reach, me.z);
            put(!sim.world.walkable(c) as u8 as f32);
        }
    }
    // Combos: who is stunned, who cannot be, and what this fighter has charged up.
    put(me.stun);
    put(me.guard / 1.5);
    put(me.meter);
    put(me.chain as f32 / 2.0);
    for k in 0..3 {
        // Negative while an enemy cannot be stunned.
        put(enemies.get(k).map_or(0.0, |(_, f)| if f.guard > 0.0 { -1.0 } else { f.stun }));
    }
    debug_assert_eq!(at, OBS);
    mask
}

/// Walk up and hit; shooters keep their distance; healers look after their side.
pub fn scripted(sim: &Sim, i: usize) -> Action {
    let me = &sim.fighters[i];
    let def = &sim.defs[me.kind];
    let mask = sim.usable(i);
    let usable = |slot: usize| mask >> (slot + 1) & 1 == 1;

    // The special is the strongest thing to do whenever it is there.
    let heal = def.all_moves().filter(|(_, m)| m.heals()).map(|(s, _)| s).find(|s| usable(*s));
    if let Some(slot) = heal {
        return Action { movement: movement::TO_ALLY, slot: slot as u8 + 1, target: target::HURT_ALLY };
    }
    let worth = |slot: usize, power: f32| if slot == SPECIAL { f32::MAX } else { power };
    let best = def
        .all_moves()
        .filter(|(s, m)| !m.heals() && !m.builds() && usable(*s))
        .max_by(|a, b| worth(a.0, a.1.power * a.1.count as f32).total_cmp(&worth(b.0, b.1.power * b.1.count as f32)))
        .map_or(0, |(s, _)| s as u8 + 1);

    let Some(e) = sim.nearest_enemy(i) else {
        return Action { movement: movement::STAY, slot: best, target: target::NEAREST };
    };
    let enemy = &sim.fighters[e];
    let distance = (enemy.x - me.x).hypot(enemy.y - me.y);
    let sees = enemy.z == me.z && sim.world.line_of_sight(me.pos(), enemy.pos());
    let healer = def.moves.iter().any(|m| m.heals());
    let shot = def
        .all_moves()
        .filter(|(s, m)| *s != SPECIAL && matches!(m.kind, MoveKind::Projectile | MoveKind::Explosion))
        .map(|(_, m)| m.range)
        .fold(0.0, f32::max);
    let walk = if healer && sim.sides()[me.side as usize] > 1 {
        if distance < 3.0 { movement::RETREAT } else { movement::TO_ALLY }
    } else if shot > 0.0 && sees && distance < shot * 0.9 {
        if distance < 3.0 && def.speed >= sim.defs[enemy.kind].speed { movement::RETREAT } else if distance < 1.5 { movement::APPROACH } else { movement::STAY }
    } else {
        movement::APPROACH
    };
    Action { movement: walk, slot: best, target: target::WEAKEST }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fighter::roster;

    #[test]
    fn observation_is_finite_and_marks_what_is_there() {
        let mut sim = Sim::new(roster(), 1);
        sim.spawn(0, 0, 0.5, 0.5).unwrap();
        let mut obs = [9.0; OBS];
        assert_eq!(observe(&sim, 0, &mut obs), 1, "nothing to hit yet");
        assert!(obs.iter().all(|v| v.is_finite()));
        let enemy = 9 + SLOTS * PER_SLOT;
        assert_eq!(obs[enemy], 0.0, "no enemy present");
        sim.spawn(2, 1, 1.5, 0.5).unwrap();
        let mask = observe(&sim, 0, &mut obs);
        let slash = 1 << (crate::fighter::BASIC + 1);
        assert_eq!(mask & slash, slash, "slash is in reach");
        assert_eq!(obs[enemy], 1.0);
    }

    #[test]
    fn the_scripted_opponent_never_builds() {
        let mut sim = Sim::new(roster(), 1);
        sim.spawn(1, 0, 10.5, 10.5).unwrap();
        sim.spawn(0, 1, 17.5, 10.5).unwrap();
        assert_eq!(sim.usable(0) >> 3 & 1, 1);
        assert_ne!(scripted(&sim, 0).slot, 3);
    }
}
