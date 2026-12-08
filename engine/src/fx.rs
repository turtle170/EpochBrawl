//! Short-lived visual effects. Kept out of the simulation so training does not pay for them.

use crate::sim::{Event, EventKind, Rng};
use crate::world::LEVEL_HEIGHT;

/// A flip-book from the sprite atlas.
pub struct Flip {
    pub pos: [f32; 3],
    pub row: u32,
    pub first: u32,
    pub frames: u32,
    pub size: f32,
    pub age: f32,
    pub life: f32,
    pub facing: f32,
}

/// A small falling cube.
pub struct Cube {
    pub pos: [f32; 3],
    velocity: [f32; 3],
    pub size: f32,
    pub color: [f32; 3],
    life: f32,
    floor: f32,
}

const MAX_CUBES: usize = 1500;
const MAX_FLIPS: usize = 300;

pub struct Effects {
    pub flips: Vec<Flip>,
    pub cubes: Vec<Cube>,
    rng: Rng,
}

impl Default for Effects {
    fn default() -> Self {
        Self { flips: Vec::new(), cubes: Vec::new(), rng: Rng::new(99) }
    }
}

impl Effects {
    pub fn clear(&mut self) {
        self.flips.clear();
        self.cubes.clear();
    }

    pub fn update(&mut self, dt: f32) {
        self.flips.retain_mut(|f| {
            f.age += dt;
            f.age < f.life
        });
        self.cubes.retain_mut(|c| {
            c.life -= dt;
            c.velocity[2] -= 14.0 * dt;
            for k in 0..3 {
                c.pos[k] += c.velocity[k] * dt;
            }
            if c.pos[2] < c.floor {
                c.pos[2] = c.floor;
                c.velocity = [0.0; 3];
            }
            c.life > 0.0
        });
    }

    fn flip(&mut self, pos: [f32; 3], row: u32, first: u32, frames: u32, size: f32, life: f32, facing: f32) {
        if self.flips.len() < MAX_FLIPS {
            self.flips.push(Flip { pos, row, first, frames, size, age: 0.0, life, facing });
        }
    }

    fn burst(&mut self, pos: [f32; 3], count: usize, color: [f32; 3], size: f32, speed: f32) {
        for _ in 0..count.min(MAX_CUBES.saturating_sub(self.cubes.len())) {
            let angle = self.rng.f32() * std::f32::consts::TAU;
            let out = self.rng.f32() * speed;
            let shade = 0.75 + self.rng.f32() * 0.4;
            let up = 1.0 + self.rng.f32() * speed;
            let life = 0.5 + self.rng.f32() * 0.8;
            self.cubes.push(Cube {
                pos,
                velocity: [angle.cos() * out, angle.sin() * out, up],
                size: size * (0.7 + self.rng.f32() * 0.6),
                color: color.map(|c| (c * shade).min(1.0)),
                life,
                floor: 0.0,
            });
        }
    }

    pub fn spawn(&mut self, e: &Event) {
        let base = e.z as f32 * LEVEL_HEIGHT;
        let at = |height: f32| [e.x, e.y, base + height];
        match e.kind {
            EventKind::Swing => self.flip([e.x + 0.6 * e.facing, e.y, base], 8, 0, 3, 1.8, 0.18, e.facing),
            EventKind::Musket => {
                self.flip([e.x + 0.9 * e.facing, e.y, base + 0.2], 8, 3, 2, 1.4, 0.1, e.facing);
                self.burst([e.x + 0.9 * e.facing, e.y, base + 0.9], 6, [0.75, 0.75, 0.75], 0.14, 1.2);
            }
            EventKind::Heal => self.flip([e.x, e.y - 0.05, base + 0.2], 9, 5, 3, 1.8, 0.45, 1.0),
            EventKind::Explosion => {
                self.flip([e.x, e.y + 0.2, base - 0.2], 9, 0, 5, e.radius * 2.6, 0.45, 1.0);
                self.burst(at(0.3), 26, [0.95, 0.55, 0.15], 0.18, 5.0);
            }
            EventKind::Break => self.burst(at(0.7), 14, [0.62, 0.6, 0.58], 0.28, 2.5),
            EventKind::Hit => self.burst(at(0.9), 3, [0.85, 0.1, 0.12], 0.1, 2.0),
            EventKind::Death => {
                self.burst(at(0.8), 18, crate::view::TEAM_COLORS[e.side as usize % 4], 0.16, 2.8);
            }
            EventKind::Dash => self.burst(at(0.1), 6, [0.6, 0.52, 0.4], 0.14, 1.5),
            EventKind::Bow => {}
            EventKind::Burst => {
                // A ring of slashes and dust as wide as the move reaches.
                for n in 0..8 {
                    let (sin, cos) = (n as f32 * std::f32::consts::TAU / 8.0).sin_cos();
                    let out = e.radius * 0.7;
                    self.flip([e.x + cos * out, e.y + sin * out, base], 8, 0, 3, 1.4, 0.22, cos.signum());
                    self.burst([e.x + cos * e.radius, e.y + sin * e.radius, base + 0.2], 3, [0.9, 0.93, 1.0], 0.12, 1.2);
                }
            }
            EventKind::Special => {
                self.flip([e.x, e.y - 0.05, base + 0.4], 8, 3, 2, 3.0, 0.25, 1.0);
                self.burst(at(1.4), 22, [1.0, 0.82, 0.2], 0.16, 3.5);
            }
        }
    }
}
