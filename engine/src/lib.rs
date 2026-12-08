pub mod audio;
pub mod brain;
pub mod ffi;
pub mod fighter;
pub mod fx;
pub mod game;
pub mod maps;
pub mod package;
pub mod ppo;
pub mod render;
pub mod script;
#[cfg(target_os = "macos")]
pub mod share_mac;
pub mod sim;
pub mod train;
pub mod view;
pub mod web;
pub mod world;

use std::sync::Arc;

use ffi::SharedFrame;
use game::Game;
use render::{Camera, Renderer, Scene};
use sim::Sim;
use train::Hub;

#[cfg(target_os = "macos")]
const BUFFERS: usize = 2;

pub struct Engine {
    renderer: Renderer,
    width: u32,
    height: u32,
    game: Game,
    audio: audio::Audio,
    atlas: view::Atlas,
    uploaded: u32,
    /// Sprite rows of player characters, in the order they follow the built-in fighters.
    custom: Vec<Vec<u8>>,
    data: Option<std::path::PathBuf>,
    /// Open only while the player has browser play switched on.
    web: Option<web::Web>,
    web_sent: f64,
    hub: Arc<Hub>,
    arena_sent: f64,
    #[cfg(target_os = "macos")]
    targets: Vec<share_mac::SharedTarget>,
    #[cfg(target_os = "macos")]
    next: usize,
    #[cfg(target_os = "macos")]
    value: u64,
    #[cfg(target_os = "macos")]
    generation: u32,
    pub(crate) error: String,
}

impl Engine {
    /// An engine that saves nothing and does not train: for tests.
    pub fn new() -> Result<Self, String> {
        Self::with_data(None)
    }

    /// The engine the app runs: brains are kept on this machine and practice starts at once.
    pub fn for_app() -> Result<Self, String> {
        let engine = Self::with_data(train::data_dir())?;
        engine.hub.start();
        Ok(engine)
    }

    fn with_data(dir: Option<std::path::PathBuf>) -> Result<Self, String> {
        let roster = fighter::roster();
        let hub = Hub::new(&roster, dir.clone());
        let mut game = Game::new(Sim::new(roster, seed()));
        game.hub = Some(hub.clone());
        let mut engine = Self {
            hub,
            arena_sent: 0.0,
            renderer: Renderer::new()?,
            width: 960,
            height: 540,
            game,
            audio: audio::Audio::default(),
            atlas: view::Atlas::built_in(),
            uploaded: 0,
            custom: Vec::new(),
            data: dir,
            web: None,
            web_sent: 0.0,
            #[cfg(target_os = "macos")]
            targets: Vec::new(),
            #[cfg(target_os = "macos")]
            next: 0,
            #[cfg(target_os = "macos")]
            value: 0,
            #[cfg(target_os = "macos")]
            generation: 0,
            error: String::new(),
        };
        for character in engine.data.as_deref().map_or_else(Vec::new, package::installed) {
            if let Err(why) = character.and_then(|c| engine.add_character(c)) {
                engine.game.notice = format!("A character was not loaded. {why}");
            }
        }
        Ok(engine)
    }

    pub fn resize(&mut self, width: u32, height: u32) -> Result<(), String> {
        let (width, height) = (width.clamp(1, 8192), height.clamp(1, 8192));
        if (width, height) != (self.width, self.height) {
            (self.width, self.height) = (width, height);
            self.game.view = (width, height);
            #[cfg(target_os = "macos")]
            self.targets.clear();
        }
        Ok(())
    }

    fn step(&mut self, dt: f32) -> (Camera, Scene) {
        let events = self.game.update(dt);
        if self.game.time - self.arena_sent > 2.0 {
            self.arena_sent = self.game.time;
            self.hub.set_arena(&self.game.sim.world, self.game.present());
        }
        if !self.game.muted {
            for e in &events {
                self.audio.play(e.kind, self.game.time);
            }
        }
        if self.uploaded != self.atlas.version {
            self.renderer.set_atlas(&self.atlas.rgba, self.atlas.width, self.atlas.height);
            self.uploaded = self.atlas.version;
        }
        let (camera, scene) = (self.game.camera(), view::scene(&self.game, &self.atlas));
        self.serve_browser(camera, &scene);
        (camera, scene)
    }

    /// Apply what a browser sent, and give it the picture about 20 times a second.
    fn serve_browser(&mut self, camera: Camera, scene: &Scene) {
        let Some(web) = &self.web else { return };
        for command in web.commands() {
            // A refused click is not the desktop player's error.
            let _ = self.game.command(&command);
        }
        if !web.watched() || self.game.time - self.web_sent < 0.05 {
            return;
        }
        self.web_sent = self.game.time;
        let mut pixels = vec![0; self.width as usize * self.height as usize * 4];
        if self.renderer.draw_to_bytes(self.width, self.height, camera, scene, &mut pixels).is_ok() {
            web.publish(pixels, self.width, self.height, self.game.state().to_string());
        }
    }

    #[cfg(target_os = "macos")]
    pub fn frame_shared(&mut self, dt: f32) -> Result<SharedFrame, String> {
        use objc2_metal::MTLSharedEvent;

        if self.targets.len() != BUFFERS {
            self.targets = (0..BUFFERS)
                .map(|_| share_mac::SharedTarget::new(&self.renderer.device, self.width, self.height))
                .collect::<Result<_, _>>()?;
            self.next = 0;
            self.generation += 1;
        }
        let (camera, scene) = self.step(dt);
        let index = self.next;
        self.next = (index + 1) % BUFFERS;
        let target = &self.targets[index];
        self.renderer.draw(&target.view, self.width, self.height, camera, &scene);
        // shortcut: waits on the CPU for the GPU, signal from the command buffer if frame time suffers.
        self.renderer.wait();
        self.value += 2;
        target.event.setSignaledValue(self.value);
        Ok(SharedFrame {
            surface: target.surface_ptr(),
            event: target.event_ptr(),
            value: self.value,
            width: self.width,
            height: self.height,
            index: index as u32,
            generation: self.generation,
        })
    }

    #[cfg(not(target_os = "macos"))]
    pub fn frame_shared(&mut self, _dt: f32) -> Result<SharedFrame, String> {
        Err("shared textures are not implemented on this system yet".into())
    }

    pub fn frame_bgra(&mut self, dt: f32, out: &mut [u8]) -> Result<(), String> {
        let (camera, scene) = self.step(dt);
        self.renderer.draw_to_bytes(self.width, self.height, camera, &scene, out)
    }

    pub fn command(&mut self, json: &str) -> Result<(), String> {
        let value: serde_json::Value = serde_json::from_str(json).map_err(|e| format!("bad command: {e}"))?;
        let path = || value["path"].as_str().map(std::path::PathBuf::from).ok_or_else(|| "a folder is needed".to_string());
        match value["cmd"].as_str() {
            Some("browser") => {
                let on = value["on"].as_bool().ok_or("on or off?")?;
                if !on {
                    self.web = None;
                } else if self.web.is_none() {
                    self.web = Some(web::Web::start()?);
                }
                Ok(())
            }
            Some("import") => self.import(&path()?),
            Some("example") => package::write_example(&path()?).map(drop),
            Some("remove_character") => self.remove_character(value["kind"].as_u64().ok_or("which character?")? as usize),
            _ => self.game.command(json),
        }
    }

    fn import(&mut self, folder: &std::path::Path) -> Result<(), String> {
        let character = package::load(folder)?;
        let known = self.game.sim.defs.iter().any(|d| d.name == character.def.name);
        if !known && self.custom.len() >= package::MAX_CHARACTERS {
            return Err(format!("only {} custom characters fit; remove one first", package::MAX_CHARACTERS));
        }
        if let Some(data) = &self.data {
            package::install(&character, data)?;
        }
        self.add_character(character)?;
        // Fighters already on the field belong to the old version.
        self.game.clear();
        self.game.kind = self.game.sim.defs.len() - 1;
        Ok(())
    }

    fn add_character(&mut self, mut character: package::Character) -> Result<(), String> {
        let builtin = self.game.sim.defs.len() - self.custom.len();
        let at = self.game.sim.defs.iter().position(|d| d.name == character.def.name);
        let slot = at.map_or(self.custom.len(), |i| i - builtin);
        character.def.row = (view::Atlas::built_in().height / view::CELL) + slot as u32;
        match at {
            Some(i) => {
                self.custom[slot] = character.row;
                self.game.sim.defs[i] = character.def.clone();
            }
            None => {
                self.custom.push(character.row);
                self.game.sim.defs.push(character.def.clone());
            }
        }
        self.hub.add_kind(character.def, character.brain);
        self.rebuild_atlas()
    }

    fn remove_character(&mut self, kind: usize) -> Result<(), String> {
        let builtin = self.game.sim.defs.len() - self.custom.len();
        if kind < builtin || kind >= self.game.sim.defs.len() {
            return Err("only your own characters can be removed".into());
        }
        let name = self.game.sim.defs[kind].name.clone();
        if let Some(data) = &self.data {
            package::uninstall(data, &name)?;
        }
        self.game.clear();
        self.game.sim.defs.remove(kind);
        for def in &mut self.game.sim.defs[kind..] {
            def.row -= 1;
        }
        self.custom.remove(kind - builtin);
        self.hub.remove_kind(&name);
        self.game.kind = 0;
        self.rebuild_atlas()
    }

    fn rebuild_atlas(&mut self) -> Result<(), String> {
        let version = self.atlas.version;
        let mut atlas = view::Atlas::built_in();
        for row in &self.custom {
            atlas.add_row(row)?;
        }
        atlas.version = version + 1;
        self.atlas = atlas;
        Ok(())
    }

    pub fn state(&mut self) -> Result<String, String> {
        let mut state = self.game.state();
        state["browser"] = self.web.as_ref().map(|w| w.url.clone()).into();
        Ok(state.to_string())
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.hub.shutdown();
    }
}

/// Only used to vary battles from run to run.
fn seed() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(1, |d| d.as_nanos() as u64)
}

/// None on a machine with no usable GPU, such as a build server; the caller's test is skipped.
#[cfg(test)]
fn test_engine(data: Option<std::path::PathBuf>) -> Option<Engine> {
    match Engine::with_data(data) {
        Ok(engine) => Some(engine),
        Err(e) if e.starts_with("no GPU adapter") => {
            eprintln!("skipped: {e}");
            None
        }
        Err(e) => panic!("{e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_a_non_uniform_frame() {
        let Some(mut engine) = test_engine(None) else { return };
        engine.resize(64, 64).unwrap();
        let mut pixels = vec![0u8; 64 * 64 * 4];
        engine.frame_bgra(0.016, &mut pixels).unwrap();
        assert!(pixels.chunks(4).any(|p| p != &pixels[..4]));
        assert!(engine.frame_bgra(0.016, &mut pixels[..16]).is_err());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn shared_frames_alternate_and_resize() {
        let Some(mut engine) = test_engine(None) else { return };
        engine.resize(64, 64).unwrap();
        let a = engine.frame_shared(0.016).unwrap();
        let b = engine.frame_shared(0.016).unwrap();
        assert!(!a.surface.is_null() && a.surface != b.surface && b.value > a.value);
        engine.resize(0, 0).unwrap();
        let c = engine.frame_shared(0.016).unwrap();
        assert_eq!((c.width, c.height), (1, 1));
        assert!(c.generation > b.generation);
    }
}

#[cfg(test)]
mod characters {
    use super::*;

    #[test]
    fn a_character_is_imported_kept_fights_and_is_removed() {
        let root = std::env::temp_dir().join(format!("eb-engine-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let data = root.join("data");
        let Some(mut engine) = test_engine(Some(data.clone())) else { return };
        let run = |engine: &mut Engine, cmd: &str, path: &std::path::Path| {
            engine.command(&serde_json::json!({ "cmd": cmd, "path": path }).to_string())
        };
        run(&mut engine, "example", &root).unwrap();
        run(&mut engine, "import", &root.join("my-character")).unwrap();
        run(&mut engine, "import", &root.join("my-character")).unwrap();
        assert_eq!(engine.game.sim.defs.len(), 9, "importing twice updates");
        assert_eq!(engine.game.sim.defs[8].row, 10);
        assert_eq!(engine.hub.kinds().len(), 9);
        assert_eq!(engine.atlas.height, 11 * view::CELL);
        engine.game.sim.spawn(8, 0, 10.5, 10.5).unwrap();
        engine.game.sim.spawn(0, 1, 16.5, 10.5).unwrap();
        for _ in 0..300 {
            engine.game.update(1.0 / 30.0);
        }
        let state: serde_json::Value = serde_json::from_str(&engine.state().unwrap()).unwrap();
        assert_eq!(state["types"][8]["custom"], true);
        assert_eq!(state["types"][8]["problem"], serde_json::Value::Null);
        drop(engine);

        let mut engine = Engine::with_data(Some(data)).unwrap();
        assert_eq!(engine.game.sim.defs.len(), 9, "still there after a restart");
        assert!(engine.command(r#"{"cmd":"remove_character","kind":0}"#).is_err());
        engine.command(r#"{"cmd":"remove_character","kind":8}"#).unwrap();
        assert_eq!((engine.game.sim.defs.len(), engine.hub.kinds().len()), (8, 8));
        assert_eq!(engine.atlas.height, 10 * view::CELL);
        assert!(engine.command(r#"{"cmd":"import","path":"/nowhere"}"#).is_err());
        assert!(engine.command(r#"{"cmd":"import"}"#).is_err());
        std::fs::remove_dir_all(root).unwrap();
    }
}

#[cfg(test)]
mod trenches {
    use super::*;

    #[test]
    fn a_fighter_in_a_trench_is_drawn_below_ground() {
        let Some(mut engine) = test_engine(None) else { return };
        engine.game.sim.spawn(0, 0, 10.5, 10.5).unwrap();
        let height = |engine: &Engine| view::scene(&engine.game, &engine.atlas).sprites[0].pos[2];
        assert_eq!(height(&engine), 0.0);
        engine.game.sim.world.dig(world::Cell::new(10, 10, 0));
        assert_eq!(height(&engine), -view::TRENCH_DEPTH);
    }
}

#[cfg(test)]
mod snapshot {
    use super::*;

    /// Draw a village battle to a PNG for a visual check:
    /// EB_SNAPSHOT=/path/out.png cargo test snapshot -- --ignored
    #[test]
    #[ignore]
    fn village_battle() {
        let path = std::env::var("EB_SNAPSHOT").expect("set EB_SNAPSHOT to the output file");
        let (w, h) = (1280u32, 800u32);
        let mut engine = Engine::new().unwrap();
        engine.resize(w, h).unwrap();
        engine.command(r#"{"cmd":"mute","on":true}"#).unwrap();
        engine.command(r#"{"cmd":"map","name":"Village"}"#).unwrap();
        for k in 0..8 {
            for n in 0..3 {
                engine.game.sim.spawn(k, 0, 3.5 + n as f32 * 1.4, 8.5 + k as f32 * 2.0);
                engine.game.sim.spawn(k, 1, 44.5 - n as f32 * 1.4, 8.5 + k as f32 * 2.0);
            }
        }
        // Some start upstairs and on roofs, to check how upper floors look.
        for (kind, x, y, z) in [(2, 23.5, 14.5, 3), (3, 24.5, 15.5, 2), (2, 11.5, 7.5, 2), (5, 11.5, 6.5, 1), (6, 36.5, 23.5, 2)] {
            if engine.game.sim.spawn(kind, 0, x, y).is_some() {
                engine.game.sim.fighters.last_mut().unwrap().z = z;
            }
        }
        let mut pixels = vec![0u8; (w * h * 4) as usize];
        let seconds: f32 = std::env::var("EB_SECONDS").ok().and_then(|s| s.parse().ok()).unwrap_or(5.0);
        for _ in 0..(seconds * 30.0) as u32 {
            engine.game.update(1.0 / 30.0);
        }
        engine.frame_bgra(1.0 / 60.0, &mut pixels).unwrap();
        for p in pixels.chunks_mut(4) {
            p.swap(0, 2);
        }
        let mut encoder = png::Encoder::new(std::fs::File::create(path).unwrap(), w, h);
        encoder.set_color(png::ColorType::Rgba);
        encoder.write_header().unwrap().write_image_data(&pixels).unwrap();
        println!("sides left: {:?}", engine.game.sim.sides());
    }
}
