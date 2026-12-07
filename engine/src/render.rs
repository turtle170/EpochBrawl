//! Instanced renderer: lit blocks, translucent blocks and upright pixel sprites.

use bytemuck::{Pod, Zeroable};

pub const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Bgra8Unorm;
const DEPTH: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
pub const TILT: f32 = 0.9; // camera pitch in radians, three-quarter view

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct Inst {
    pub pos: [f32; 3],
    pub size: [f32; 3],
    pub color: [f32; 4],
    pub uv: [f32; 4],
}

#[derive(Clone, Copy)]
pub struct Camera {
    pub center: [f32; 2],
    /// Pixels per world unit.
    pub zoom: f32,
}

impl Camera {
    /// Screen pixel to a point on the ground plane.
    pub fn ground_at(&self, px: f32, py: f32, w: u32, h: u32) -> [f32; 2] {
        [
            self.center[0] + (px - w as f32 * 0.5) / self.zoom,
            self.center[1] - (h as f32 * 0.5 - py) / (self.zoom * TILT.sin()),
        ]
    }
}

#[derive(Default)]
pub struct Scene {
    pub blocks: Vec<Inst>,
    pub ghosts: Vec<Inst>,
    pub sprites: Vec<Inst>,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct CameraUniform {
    center: [f32; 2],
    scale: [f32; 2],
    tilt: [f32; 2],
    pad: [f32; 2],
}

pub struct Renderer {
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    blocks: wgpu::RenderPipeline,
    ghosts: wgpu::RenderPipeline,
    sprites: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    bind: wgpu::BindGroup,
    camera: wgpu::Buffer,
    sampler: wgpu::Sampler,
    instances: wgpu::Buffer,
    capacity: u64,
    depth: Option<(u32, u32, wgpu::TextureView)>,
}

impl Renderer {
    pub fn new() -> Result<Self, String> {
        let instance = wgpu::Instance::default();
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            ..Default::default()
        }))
        .map_err(|e| format!("no GPU adapter: {e}"))?;
        let (device, queue) = pollster::block_on(adapter.request_device(&Default::default()))
            .map_err(|e| format!("no GPU device: {e}"))?;

        let shader = device.create_shader_module(wgpu::include_wgsl!("shader.wgsl"));
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: None,
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: None,
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });

        let attributes = wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Float32x4, 3 => Float32x4];
        let pipeline = |vs: &str, fs: &str, translucent: bool| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: None,
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some(vs),
                    compilation_options: Default::default(),
                    buffers: &[Some(wgpu::VertexBufferLayout {
                        array_stride: std::mem::size_of::<Inst>() as u64,
                        step_mode: wgpu::VertexStepMode::Instance,
                        attributes: &attributes,
                    })],
                },
                primitive: Default::default(),
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH,
                    depth_write_enabled: Some(!translucent),
                    depth_compare: Some(wgpu::CompareFunction::LessEqual),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(fs),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: FORMAT,
                        blend: translucent.then_some(wgpu::BlendState::ALPHA_BLENDING),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let blocks = pipeline("vs_cube", "fs_cube", false);
        let ghosts = pipeline("vs_cube", "fs_cube", true);
        let sprites = pipeline("vs_sprite", "fs_sprite", false);

        let camera = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: std::mem::size_of::<CameraUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let sampler = device.create_sampler(&Default::default()); // nearest: crisp pixels
        let bind = bind_atlas(&device, &queue, &layout, &camera, &sampler, &[255; 4], 1, 1);
        let capacity = 4096;
        let instances = instance_buffer(&device, capacity);
        Ok(Self { device, queue, blocks, ghosts, sprites, layout, bind, camera, sampler, instances, capacity, depth: None })
    }

    /// Replace the sprite atlas with tightly packed RGBA pixels.
    pub fn set_atlas(&mut self, rgba: &[u8], w: u32, h: u32) {
        self.bind = bind_atlas(&self.device, &self.queue, &self.layout, &self.camera, &self.sampler, rgba, w, h);
    }

    pub fn draw(&mut self, target: &wgpu::TextureView, w: u32, h: u32, camera: Camera, scene: &Scene) {
        if !matches!(&self.depth, Some((dw, dh, _)) if *dw == w && *dh == h) {
            let texture = self.device.create_texture(&wgpu::TextureDescriptor {
                label: None,
                size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: DEPTH,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
        texture_binding_view_dimension: None,
            });
            self.depth = Some((w, h, texture.create_view(&Default::default())));
        }

        let uniform = CameraUniform {
            center: camera.center,
            scale: [2.0 * camera.zoom / w as f32, 2.0 * camera.zoom / h as f32],
            tilt: [TILT.sin(), TILT.cos()],
            pad: [0.0; 2],
        };
        self.queue.write_buffer(&self.camera, 0, bytemuck::bytes_of(&uniform));

        let total = (scene.blocks.len() + scene.sprites.len() + scene.ghosts.len()) as u64;
        if total > self.capacity {
            self.capacity = total.next_power_of_two();
            self.instances = instance_buffer(&self.device, self.capacity);
        }
        let stride = std::mem::size_of::<Inst>() as u64;
        let mut offset = 0;
        for list in [&scene.blocks, &scene.sprites, &scene.ghosts] {
            if !list.is_empty() {
                self.queue.write_buffer(&self.instances, offset, bytemuck::cast_slice(list));
            }
            offset += list.len() as u64 * stride;
        }

        let depth = &self.depth.as_ref().expect("created above").2;
        let mut encoder = self.device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: None,
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color { r: 0.10, g: 0.11, b: 0.17, a: 1.0 }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: depth,
                    depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(1.0), store: wgpu::StoreOp::Store }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_bind_group(0, &self.bind, &[]);
            pass.set_vertex_buffer(0, self.instances.slice(..));
            let (b, s, g) = (scene.blocks.len() as u32, scene.sprites.len() as u32, scene.ghosts.len() as u32);
            pass.set_pipeline(&self.blocks);
            pass.draw(0..24, 0..b);
            pass.set_pipeline(&self.sprites);
            pass.draw(0..6, b..b + s);
            pass.set_pipeline(&self.ghosts);
            pass.draw(0..24, b + s..b + s + g);
        }
        self.queue.submit([encoder.finish()]);
    }

    pub fn wait(&self) {
        let _ = self.device.poll(wgpu::PollType::wait_indefinitely());
    }

    /// Render off screen and copy the BGRA pixels back (fallback path, browser play, tests).
    pub fn draw_to_bytes(&mut self, w: u32, h: u32, camera: Camera, scene: &Scene, out: &mut [u8]) -> Result<(), String> {
        let need = w as usize * h as usize * 4;
        if out.len() < need {
            return Err(format!("buffer too small: {} < {need}", out.len()));
        }
        let texture = self.device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        texture_binding_view_dimension: None,
        });
        self.draw(&texture.create_view(&Default::default()), w, h, camera, scene);
        let row = (w * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: row as u64 * h as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = self.device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_buffer(
            texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: None },
            },
            wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        );
        self.queue.submit([encoder.finish()]);
        buffer.slice(..).map_async(wgpu::MapMode::Read, |_| {});
        self.wait();
        let data = buffer.slice(..).get_mapped_range().map_err(|e| e.to_string())?;
        for (src, dst) in data.chunks(row as usize).zip(out[..need].chunks_mut(w as usize * 4)) {
            dst.copy_from_slice(&src[..w as usize * 4]);
        }
        Ok(())
    }
}

fn instance_buffer(device: &wgpu::Device, capacity: u64) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: capacity * std::mem::size_of::<Inst>() as u64,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

#[allow(clippy::too_many_arguments)]
fn bind_atlas(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    layout: &wgpu::BindGroupLayout,
    camera: &wgpu::Buffer,
    sampler: &wgpu::Sampler,
    rgba: &[u8],
    w: u32,
    h: u32,
) -> wgpu::BindGroup {
    let size = wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 };
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    queue.write_texture(
        texture.as_image_copy(),
        rgba,
        wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(w * 4), rows_per_image: None },
        size,
    );
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout,
        entries: &[
            wgpu::BindGroupEntry { binding: 0, resource: camera.as_entire_binding() },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::TextureView(&texture.create_view(&Default::default())),
            },
            wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(sampler) },
        ],
    })
}
