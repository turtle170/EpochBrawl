pub mod audio;
pub mod brain;
pub mod ffi;
pub mod fighter;
pub mod fx;
pub mod game;
pub mod maps;
pub mod ppo;
pub mod render;
#[cfg(target_os = "macos")]
pub mod share_mac;
pub mod sim;
pub mod train;
pub mod view;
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
        let hub = Hub::new(&roster, dir);
        let mut game = Game::new(Sim::new(roster, seed()));
        game.hub = Some(hub.clone());
        Ok(Self {
            hub,
            arena_sent: 0.0,
            renderer: Renderer::new()?,
            width: 960,
            height: 540,
            game,
            audio: audio::Audio::default(),
            atlas: view::Atlas::built_in(),
            uploaded: 0,
            #[cfg(target_os = "macos")]
            targets: Vec::new(),
            #[cfg(target_os = "macos")]
            next: 0,
            #[cfg(target_os = "macos")]
            value: 0,
            #[cfg(target_os = "macos")]
            generation: 0,
            error: String::new(),
        })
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
        (self.game.camera(), view::scene(&self.game, &self.atlas))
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
        self.game.command(json)
    }

    pub fn state(&mut self) -> Result<String, String> {
        Ok(self.game.state().to_string())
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_a_non_uniform_frame() {
        let mut engine = Engine::new().expect("a GPU is required for this test");
        engine.resize(64, 64).unwrap();
        let mut pixels = vec![0u8; 64 * 64 * 4];
        engine.frame_bgra(0.016, &mut pixels).unwrap();
        assert!(pixels.chunks(4).any(|p| p != &pixels[..4]));
        assert!(engine.frame_bgra(0.016, &mut pixels[..16]).is_err());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn shared_frames_alternate_and_resize() {
        let mut engine = Engine::new().expect("a GPU is required for this test");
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
