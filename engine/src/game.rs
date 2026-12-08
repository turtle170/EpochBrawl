//! What the player does: tools, modes, commands from the app, and the state sent back.

use std::sync::Arc;

use serde::Deserialize;

use crate::fighter::{BASIC, SPECIAL};
use crate::brain::{self, OBS};
use crate::fx::Effects;
use crate::maps;
use crate::ppo::Net;
use crate::train::{self, Hub, Settings};
use crate::render::{Camera, TILT};
use crate::sim::{Event, Sim, MAX_FIGHTERS, SIDES, TICK};
use crate::world::{Cell, H, W, WALL_HP};

#[derive(Clone, Copy, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    #[default]
    Sandbox,
    Team,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Tool {
    #[default]
    Fighter,
    Wall,
    Water,
    Building,
    Erase,
}

#[derive(Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case", deny_unknown_fields)]
enum Command {
    Pointer {
        phase: Phase,
        x: f32,
        y: f32,
        #[serde(default)]
        right: bool,
    },
    Zoom { delta: f32 },
    Tool { tool: Tool },
    Select { kind: usize },
    Side { side: u8 },
    Building { index: usize },
    Pause { on: bool },
    Mute { on: bool },
    Speed { value: f32 },
    Mode { mode: Mode },
    Map { name: String },
    Clear,
    Start,
    /// How many fighters one click puts down.
    Squad { size: usize },
    /// Practice threads: zero stops all learning.
    Pace { cores: u64 },
    /// All cores at full priority, whatever the pace.
    Unleash { on: bool },
    /// Any subset of the learning settings.
    Tune { settings: serde_json::Map<String, serde_json::Value> },
    TuneDefaults,
    /// "reset", "save" or "restore"; without a kind it applies to all.
    Brain {
        action: String,
        #[serde(default)]
        kind: Option<usize>,
    },
}

#[derive(Clone, Copy, PartialEq, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Phase {
    Down,
    Move,
    Up,
}

#[derive(Clone, Copy)]
enum Drag {
    /// Using the tool; holds where the last thing was put down.
    Paint(f32, f32),
    /// Right button: moving the camera; holds the last pointer position.
    Pan(f32, f32),
}

const MAX_SQUAD: usize = 25;
/// Tiles between the members of a squad.
const SQUAD_GAP: f32 = 1.1;

/// Columns and rows of the block a squad stands in.
fn square(size: usize) -> (usize, usize) {
    let across = (size as f32).sqrt().ceil().max(1.0) as usize;
    (across, size.div_ceil(across))
}

pub struct Game {
    pub sim: Sim,
    /// Learned brains. Without them the scripted brain plays.
    pub hub: Option<Arc<Hub>>,
    pub effects: Effects,
    pub mode: Mode,
    /// Team battles wait for Start; the sandbox always runs.
    pub running: bool,
    pub paused: bool,
    pub muted: bool,
    pub speed: f32,
    pub tool: Tool,
    pub kind: usize,
    pub side: u8,
    /// Fighters placed by one click, in a block.
    pub squad: usize,
    pub building: usize,
    pub map: String,
    pub winner: Option<u8>,
    /// Something the player should be told once, such as a character that would not load.
    pub notice: String,
    pub view: (u32, u32),
    pub time: f64,
    /// How far between the last tick and the next, for drawing.
    pub blend: f32,
    center: [f32; 2],
    zoom: f32,
    drag: Option<Drag>,
    accumulator: f32,
}

const MAX_STEPS_PER_FRAME: u32 = 12;
/// Types after these are the player's own.
const BUILT_IN: usize = 8;

impl Game {
    pub fn new(sim: Sim) -> Self {
        Self {
            sim,
            hub: None,
            effects: Effects::default(),
            mode: Mode::Sandbox,
            running: true,
            paused: false,
            muted: false,
            speed: 1.0,
            tool: Tool::Fighter,
            kind: 0,
            side: 0,
            squad: 1,
            building: 0,
            map: maps::MAPS[0].to_string(),
            winner: None,
            notice: String::new(),
            view: (960, 540),
            time: 0.0,
            blend: 1.0,
            center: [W as f32 / 2.0, H as f32 / 2.0],
            zoom: 1.0,
            drag: None,
            accumulator: 0.0,
        }
    }

    pub fn camera(&self) -> Camera {
        let (w, h) = (self.view.0 as f32, self.view.1 as f32);
        let fit = (w / (W as f32 + 2.0)).min(h / (H as f32 * TILT.sin() + 4.0));
        Camera { center: self.center, zoom: fit.max(0.1) * self.zoom }
    }

    /// Advance by `dt` seconds of wall-clock time and return what happened.
    pub fn update(&mut self, dt: f32) -> Vec<Event> {
        let dt = if dt.is_finite() { dt.clamp(0.0, 0.1) } else { 0.0 };
        self.time += dt as f64;
        let mut events = Vec::new();
        if !self.paused && self.running {
            self.accumulator += dt * self.speed;
            let nets: Vec<Arc<Net>> = self.hub.as_ref().map_or_else(Vec::new, |h| h.kinds().iter().map(|k| k.net()).collect());
            let mut steps = 0;
            while self.accumulator >= TICK && steps < MAX_STEPS_PER_FRAME {
                self.tick(&mut events, &nets);
                self.accumulator -= TICK;
                steps += 1;
            }
            // Drop time we cannot catch up on.
            self.accumulator = self.accumulator.min(TICK);
            self.blend = self.accumulator / TICK;
        } else {
            self.blend = 1.0;
        }
        if !self.paused {
            self.effects.update(dt * self.speed);
        }
        for e in &events {
            self.effects.spawn(e);
        }
        events
    }

    fn tick(&mut self, events: &mut Vec<Event>, nets: &[Arc<Net>]) {
        let fighting = self.sim.sides().iter().filter(|n| **n > 0).count();
        for i in 0..self.sim.fighters.len() {
            if self.sim.due(i) {
                let action = match nets.get(self.sim.fighters[i].kind) {
                    Some(net) => {
                        let mut obs = [0.0; OBS];
                        let mask = brain::observe(&self.sim, i, &mut obs);
                        net.play(&obs, mask, &mut self.sim.rng)
                    }
                    None => brain::scripted(&self.sim, i),
                };
                self.sim.act(i, action);
            }
        }
        self.sim.step();
        events.append(&mut self.sim.events);
        self.sim.sweep();
        let sides = self.sim.sides();
        if self.mode == Mode::Team && fighting > 1 && sides.iter().filter(|n| **n > 0).count() <= 1 {
            self.winner = sides.iter().position(|n| *n > 0).map(|s| s as u8);
            self.running = false;
        }
    }

    pub fn command(&mut self, json: &str) -> Result<(), String> {
        let command: Command = serde_json::from_str(json).map_err(|e| format!("bad command: {e}"))?;
        match command {
            Command::Pointer { phase, x, y, right } => self.pointer(phase, x, y, right)?,
            Command::Zoom { delta } => {
                if !delta.is_finite() {
                    return Err("zoom must be a number".into());
                }
                self.zoom = (self.zoom * 1.12f32.powf(delta.clamp(-5.0, 5.0))).clamp(0.6, 5.0);
                if self.zoom <= 1.0 {
                    self.center = [W as f32 / 2.0, H as f32 / 2.0];
                }
            }
            Command::Tool { tool } => self.tool = tool,
            Command::Select { kind } => {
                if kind >= self.sim.defs.len() {
                    return Err("no such fighter".into());
                }
                self.kind = kind;
                self.tool = Tool::Fighter;
            }
            Command::Side { side } => {
                if side as usize >= SIDES {
                    return Err("no such side".into());
                }
                self.side = side;
            }
            Command::Building { index } => {
                if index >= maps::BUILDINGS.len() {
                    return Err("no such building".into());
                }
                self.building = index;
                self.tool = Tool::Building;
            }
            Command::Pause { on } => self.paused = on,
            Command::Mute { on } => self.muted = on,
            Command::Speed { value } => {
                if !value.is_finite() {
                    return Err("speed must be a number".into());
                }
                self.speed = value.clamp(0.25, 4.0);
            }
            Command::Mode { mode } => {
                self.mode = mode;
                self.clear();
            }
            Command::Map { name } => {
                self.sim.world = maps::load(&name).ok_or("no such map")?;
                self.map = name;
                self.clear();
            }
            Command::Clear => self.clear(),
            Command::Squad { size } => self.squad = size.clamp(1, MAX_SQUAD),
            Command::Pace { cores } => self.hub()?.set_pace(cores),
            Command::Unleash { on } => self.hub()?.set_unleashed(on),
            Command::Tune { settings } => {
                let hub = self.hub()?;
                let mut merged = serde_json::to_value(hub.settings()).map_err(|e| e.to_string())?;
                for (key, value) in settings {
                    merged[key] = value;
                }
                let new: Settings = serde_json::from_value(merged).map_err(|e| format!("bad setting: {e}"))?;
                hub.set_settings(new);
            }
            Command::TuneDefaults => self.hub()?.set_settings(Settings::default()),
            Command::Brain { action, kind } => self.hub()?.brain_action(&action, kind)?,
            Command::Start => {
                if self.mode == Mode::Team {
                    if self.sim.sides().iter().filter(|n| **n > 0).count() < 2 {
                        return Err("put fighters on both halves first".into());
                    }
                    self.running = true;
                    self.winner = None;
                }
            }
        }
        Ok(())
    }

    fn hub(&self) -> Result<&Arc<Hub>, String> {
        self.hub.as_ref().ok_or_else(|| "learning is not available".to_string())
    }

    /// Which types are on the field, for practice to focus on.
    pub fn present(&self) -> Vec<usize> {
        let mut kinds: Vec<usize> = self.sim.fighters.iter().map(|f| f.kind).collect();
        kinds.sort_unstable();
        kinds.dedup();
        kinds
    }

    pub fn clear(&mut self) {
        self.sim.clear();
        self.effects.clear();
        self.running = self.mode == Mode::Sandbox;
        self.winner = None;
        self.accumulator = 0.0;
    }

    fn pointer(&mut self, phase: Phase, px: f32, py: f32, right: bool) -> Result<(), String> {
        if !px.is_finite() || !py.is_finite() {
            return Err("pointer position must be a number".into());
        }
        let camera = self.camera();
        let [x, y] = camera.ground_at(px, py, self.view.0, self.view.1);
        match (phase, self.drag) {
            (Phase::Down, _) if right => self.drag = Some(Drag::Pan(px, py)),
            (Phase::Down, _) => {
                self.use_tool(x, y);
                self.drag = Some(Drag::Paint(x, y));
            }
            (Phase::Move, Some(Drag::Paint(lx, ly))) => {
                let spacing = match self.tool {
                    // The next squad starts clear of the last.
                    Tool::Fighter => square(self.squad).0 as f32 * SQUAD_GAP,
                    Tool::Building => 7.0,
                    _ => 0.3,
                };
                if (x - lx).hypot(y - ly) >= spacing {
                    self.use_tool(x, y);
                    self.drag = Some(Drag::Paint(x, y));
                }
            }
            (Phase::Move, Some(Drag::Pan(lx, ly))) => {
                self.center[0] = (self.center[0] - (px - lx) / camera.zoom).clamp(0.0, W as f32);
                self.center[1] = (self.center[1] - (py - ly) / (camera.zoom * TILT.sin())).clamp(0.0, H as f32);
                self.drag = Some(Drag::Pan(px, py));
            }
            (Phase::Move, None) => {}
            (Phase::Up, _) => self.drag = None,
        }
        Ok(())
    }

    fn use_tool(&mut self, x: f32, y: f32) {
        if !(0.0..W as f32).contains(&x) || !(0.0..H as f32).contains(&y) {
            return;
        }
        let (tx, ty) = (x as i32, y as i32);
        match self.tool {
            Tool::Fighter => {
                // In a team battle the half you click decides the team, and joining stops once it starts.
                let side = match self.mode {
                    Mode::Sandbox => self.side,
                    Mode::Team if self.running => return,
                    Mode::Team => (x >= W as f32 / 2.0) as u8,
                };
                self.winner = None;
                let (across, down) = square(self.squad);
                for n in 0..self.squad {
                    let dx = ((n % across) as f32 - (across - 1) as f32 / 2.0) * SQUAD_GAP;
                    let dy = ((n / across) as f32 - (down - 1) as f32 / 2.0) * SQUAD_GAP;
                    // Places off the map or inside walls are simply left empty.
                    self.sim.spawn(self.kind, side, x + dx, y + dy);
                }
            }
            Tool::Wall => {
                self.sim.world.set_water(tx, ty, false);
                self.sim.world.set_wall(Cell::new(tx, ty, 0), WALL_HP);
            }
            Tool::Water => {
                self.sim.world.clear_tile(tx, ty);
                self.sim.world.set_water(tx, ty, true);
            }
            Tool::Building => {
                let (left, top) = maps::centred(self.building, tx, ty);
                maps::stamp(&mut self.sim.world, self.building, left, top);
            }
            Tool::Erase => {
                self.sim.fighters.retain(|f| (f.x - x).hypot(f.y - y) > 1.2);
                for dy in -1..=1 {
                    for dx in -1..=1 {
                        self.sim.world.clear_tile(tx + dx, ty + dy);
                    }
                }
            }
        }
    }

    /// Everything the app's panels show.
    pub fn state(&self) -> serde_json::Value {
        let mut counts = vec![0usize; self.sim.defs.len()];
        for f in &self.sim.fighters {
            counts[f.kind] += 1;
        }
        let kinds = self.hub.as_ref().map_or_else(Vec::new, |h| h.kinds());
        let types: Vec<_> = self
            .sim
            .defs
            .iter()
            .enumerate()
            .map(|(i, def)| {
                let kind = kinds.get(i);
                serde_json::json!({
                    "name": def.name,
                    "count": counts[i],
                    "generation": kind.map_or(0, |k| k.generation.load(std::sync::atomic::Ordering::Relaxed)),
                    "skill": kind.and_then(|k| k.score()),
                    "custom": i >= BUILT_IN,
                    "hp": def.hp,
                    "speed": def.speed,
                    "moves": std::iter::once((BASIC, &def.basic))
                        .chain(def.moves.iter().enumerate())
                        .chain(std::iter::once((SPECIAL, &def.special)))
                        .map(|(slot, m)| serde_json::json!({
                        "role": match slot { BASIC => "M1", SPECIAL => "Special", _ => "Skill" },
                        "name": m.name,
                        "kind": m.kind,
                        "power": m.power,
                        "count": m.count,
                        "cooldown": m.cooldown,
                    })).collect::<Vec<_>>(),
                    "problem": def.all_moves().find_map(|(_, m)| m.broken.get().map(|why| format!("{}: {why}", m.name))),
                })
            })
            .collect();
        let learning = self.hub.as_ref().map(|h| {
            serde_json::json!({
                "pace": h.pace(),
                "max_pace": train::max_pace(),
                "unleashed": h.unleashed(),
                "learned": h.learned(),
                "battles": h.battles.load(std::sync::atomic::Ordering::Relaxed),
                "settings": h.settings(),
            })
        });
        serde_json::json!({
            "mode": match self.mode { Mode::Sandbox => "sandbox", Mode::Team => "team" },
            "running": self.running,
            "paused": self.paused,
            "muted": self.muted,
            "speed": self.speed,
            "tool": format!("{:?}", self.tool).to_lowercase(),
            "kind": self.kind,
            "side": self.side,
            "squad": self.squad,
            "building": self.building,
            "map": self.map,
            "winner": self.winner,
            "notice": self.notice,
            "sides": self.sim.sides(),
            "full": self.sim.fighters.len() >= MAX_FIGHTERS,
            "types": types,
            "learning": learning,
            "maps": maps::MAPS,
            "buildings": maps::BUILDINGS,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fighter::roster;

    fn game() -> Game {
        let mut game = Game::new(Sim::new(roster(), 1));
        game.view = (1000, 800);
        game
    }

    fn click(game: &mut Game, x: f32, y: f32) {
        game.command(&format!(r#"{{"cmd":"pointer","phase":"down","x":{x},"y":{y}}}"#)).unwrap();
        game.command(&format!(r#"{{"cmd":"pointer","phase":"up","x":{x},"y":{y}}}"#)).unwrap();
    }

    #[test]
    fn a_click_in_the_middle_places_a_fighter_there() {
        let mut game = game();
        click(&mut game, 500.0, 400.0);
        let f = &game.sim.fighters[0];
        assert!((f.x - W as f32 / 2.0).abs() < 0.1 && (f.y - H as f32 / 2.0).abs() < 0.1);
    }

    #[test]
    fn a_click_can_place_a_whole_squad() {
        let mut game = game();
        game.command(r#"{"cmd":"squad","size":9}"#).unwrap();
        click(&mut game, 500.0, 400.0);
        assert_eq!(game.sim.fighters.len(), 9);
        game.command(r#"{"cmd":"squad","size":1000}"#).unwrap();
        assert_eq!(game.squad, MAX_SQUAD);
        game.command(r#"{"cmd":"squad","size":0}"#).unwrap();
        assert_eq!(game.squad, 1);
        let card = &game.state()["types"][0]["moves"];
        assert_eq!((card[0]["role"].as_str(), card[3]["role"].as_str()), (Some("M1"), Some("Special")));
    }

    #[test]
    fn bad_commands_are_errors() {
        let mut game = game();
        for bad in [
            "",
            "{",
            "{}",
            r#"{"cmd":"launch"}"#,
            r#"{"cmd":"zoom"}"#,
            r#"{"cmd":"zoom","delta":1e999}"#,
            r#"{"cmd":"select","kind":99}"#,
            r#"{"cmd":"side","side":-1}"#,
            r#"{"cmd":"speed","value":null}"#,
            r#"{"cmd":"map","name":"../etc"}"#,
            r#"{"cmd":"pointer","phase":"down","x":null,"y":1}"#,
        ] {
            assert!(game.command(bad).is_err(), "{bad}");
        }
        game.command(r#"{"cmd":"pointer","phase":"down","x":1e30,"y":-1e30}"#).unwrap();
        assert!(game.sim.fighters.is_empty());
    }

    #[test]
    fn team_battles_wait_for_start_and_name_a_winner() {
        let mut game = game();
        game.command(r#"{"cmd":"mode","mode":"team"}"#).unwrap();
        click(&mut game, 400.0, 400.0);
        assert!(game.command(r#"{"cmd":"start"}"#).is_err(), "one team is not enough");
        click(&mut game, 600.0, 400.0);
        game.command(r#"{"cmd":"select","kind":4}"#).unwrap();
        click(&mut game, 650.0, 400.0);
        assert_eq!(game.sim.sides(), [1, 2, 0, 0]);
        let x = game.sim.fighters[0].x;
        game.update(0.1);
        assert_eq!(game.sim.fighters[0].x, x);
        game.command(r#"{"cmd":"start"}"#).unwrap();
        for _ in 0..2000 {
            game.update(0.05);
        }
        assert_eq!(game.winner, Some(1));
        assert!(!game.running);
    }

    #[test]
    fn tuning_commands_reach_the_learning_settings() {
        let mut game = game();
        assert!(game.command(r#"{"cmd":"pace","cores":0}"#).is_err(), "no learning attached");
        assert!(game.command(r#"{"cmd":"unleash","on":true}"#).is_err(), "no learning attached");
        game.hub = Some(Hub::new(&game.sim.defs, None));
        game.command(r#"{"cmd":"tune","settings":{"aggression":0.9,"batch":1}}"#).unwrap();
        let s = game.state();
        assert!((s["learning"]["settings"]["aggression"].as_f64().unwrap() - 0.9).abs() < 1e-6);
        assert_eq!(s["learning"]["settings"]["batch"], 256);
        assert!(game.command(r#"{"cmd":"tune","settings":{"cheat":1}}"#).is_err());
        assert!(game.command(r#"{"cmd":"tune","settings":{"aggression":"lots"}}"#).is_err());
        game.command(r#"{"cmd":"pace","cores":0}"#).unwrap();
        assert!(game.command(r#"{"cmd":"pace","cores":-1}"#).is_err());
        game.command(r#"{"cmd":"tune_defaults"}"#).unwrap();
        assert_eq!(game.state()["learning"]["pace"], 0, "defaults leave the pace alone");
        game.command(r#"{"cmd":"unleash","on":true}"#).unwrap();
        assert_eq!(game.state()["learning"]["unleashed"], true);
        assert_eq!(game.state()["learning"]["learned"], 0);
        game.command(r#"{"cmd":"unleash","on":false}"#).unwrap();
        game.command(r#"{"cmd":"brain","action":"reset","kind":2}"#).unwrap();
        click(&mut game, 500.0, 400.0);
        for _ in 0..30 {
            game.update(0.05);
        }
        assert_eq!(game.present(), vec![0]);
    }

    #[test]
    fn erase_and_clear_remove_things() {
        let mut game = game();
        click(&mut game, 500.0, 400.0);
        game.command(r#"{"cmd":"tool","tool":"erase"}"#).unwrap();
        click(&mut game, 500.0, 400.0);
        assert!(game.sim.fighters.is_empty());
        game.command(r#"{"cmd":"tool","tool":"wall"}"#).unwrap();
        click(&mut game, 500.0, 400.0);
        assert_eq!(game.sim.world.wall(Cell::new(24, 16, 0)), WALL_HP);
        game.command(r#"{"cmd":"map","name":"Open field"}"#).unwrap();
        assert_eq!(game.sim.world.wall(Cell::new(24, 16, 0)), 0);
        assert_eq!(game.state()["types"].as_array().unwrap().len(), 8);
    }
}
