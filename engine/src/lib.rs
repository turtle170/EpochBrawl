pub mod ffi;
pub mod render;
#[cfg(target_os = "macos")]
pub mod share_mac;

use ffi::SharedFrame;
use render::{Camera, Inst, Renderer, Scene};

const BUFFERS: usize = 2;

pub struct Engine {
    renderer: Renderer,
    width: u32,
    height: u32,
    time: f32,
    #[cfg(target_os = "macos")]
    targets: Vec<share_mac::SharedTarget>,
    next: usize,
    value: u64,
    generation: u32,
    pub(crate) error: String,
}

impl Engine {
    pub fn new() -> Result<Self, String> {
        Ok(Self {
            renderer: Renderer::new()?,
            width: 960,
            height: 540,
            time: 0.0,
            #[cfg(target_os = "macos")]
            targets: Vec::new(),
            next: 0,
            value: 0,
            generation: 0,
            error: String::new(),
        })
    }

    pub fn resize(&mut self, width: u32, height: u32) -> Result<(), String> {
        let (width, height) = (width.clamp(1, 8192), height.clamp(1, 8192));
        if (width, height) != (self.width, self.height) {
            (self.width, self.height) = (width, height);
            #[cfg(target_os = "macos")]
            self.targets.clear();
        }
        Ok(())
    }

    fn step(&mut self, dt: f32) -> (Camera, Scene) {
        self.time += dt.clamp(0.0, 0.1);
        let mut scene = Scene::default();
        for x in 0..12 {
            for y in 0..8 {
                let wave = ((x as f32 + self.time * 3.0).sin() + (y as f32 + self.time * 2.0).cos()) * 0.3;
                scene.blocks.push(Inst {
                    pos: [x as f32, y as f32, 0.0],
                    size: [0.95, 0.95, 1.0 + wave],
                    color: [0.3, 0.5 + wave * 0.4, 0.4, 1.0],
                    uv: [0.0; 4],
                });
            }
        }
        (Camera { center: [6.0, 4.0], zoom: self.height as f32 / 12.0 }, scene)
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

    pub fn command(&mut self, _json: &str) -> Result<(), String> {
        Ok(())
    }

    pub fn state(&mut self) -> Result<String, String> {
        Ok("{}".into())
    }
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
