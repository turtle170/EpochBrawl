//! IOSurface-backed render targets that Avalonia's compositor can import.

use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2_core_foundation::{CFDictionary, CFNumber, CFRetained, CFString, CFType};
use objc2_io_surface::{
    kIOSurfaceBytesPerElement, kIOSurfaceHeight, kIOSurfacePixelFormat, kIOSurfaceWidth, IOSurfaceRef,
};
use objc2_metal::{
    MTLDevice, MTLPixelFormat, MTLSharedEvent, MTLTextureDescriptor, MTLTextureType, MTLTextureUsage,
};

use crate::render::FORMAT;

pub struct SharedTarget {
    pub surface: CFRetained<IOSurfaceRef>,
    pub event: Retained<ProtocolObject<dyn MTLSharedEvent>>,
    pub view: wgpu::TextureView,
    _texture: wgpu::Texture,
}

impl SharedTarget {
    pub fn new(device: &wgpu::Device, width: u32, height: u32) -> Result<Self, String> {
        let surface = create_surface(width, height)?;
        // The Metal texture must come from wgpu's own device.
        let hal = unsafe { device.as_hal::<wgpu::hal::api::Metal>() }.ok_or("wgpu is not running on Metal")?;
        let raw = hal.raw_device();

        let desc = unsafe {
            MTLTextureDescriptor::texture2DDescriptorWithPixelFormat_width_height_mipmapped(
                MTLPixelFormat::BGRA8Unorm,
                width as usize,
                height as usize,
                false,
            )
        };
        desc.setUsage(MTLTextureUsage::RenderTarget | MTLTextureUsage::ShaderRead);
        let metal = raw
            .newTextureWithDescriptor_iosurface_plane(&desc, &surface, 0)
            .ok_or("Metal could not wrap the IOSurface")?;
        let event = raw.newSharedEvent().ok_or("no Metal shared event")?;

        let size = wgpu::Extent3d { width, height, depth_or_array_layers: 1 };
        let hal_texture = unsafe {
            wgpu::hal::metal::Device::texture_from_raw(
                metal,
                FORMAT,
                MTLTextureType::Type2D,
                1,
                1,
                wgpu::hal::CopyExtent { width, height, depth: 1 },
                None,
            )
        };
        drop(hal);
        let texture = unsafe {
            device.create_texture_from_hal::<wgpu::hal::api::Metal>(
                hal_texture,
                &wgpu::TextureDescriptor {
                    label: Some("shared"),
                    size,
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: FORMAT,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                    view_formats: &[],
        texture_binding_view_dimension: None,
                },
                wgpu::TextureUses::UNINITIALIZED,
                false,
            )
        };
        let view = texture.create_view(&Default::default());
        Ok(Self { surface, event, view, _texture: texture })
    }

    pub fn surface_ptr(&self) -> *mut std::ffi::c_void {
        CFRetained::as_ptr(&self.surface).as_ptr().cast()
    }

    pub fn event_ptr(&self) -> *mut std::ffi::c_void {
        Retained::as_ptr(&self.event) as *mut std::ffi::c_void
    }
}

fn create_surface(width: u32, height: u32) -> Result<CFRetained<IOSurfaceRef>, String> {
    let number = |v: i64| CFNumber::new_i64(v);
    let (w, h, bytes, format) = (
        number(width.into()),
        number(height.into()),
        number(4),
        number(i64::from(u32::from_be_bytes(*b"BGRA"))),
    );
    let keys: [&CFString; 4] = unsafe { [kIOSurfaceWidth, kIOSurfaceHeight, kIOSurfaceBytesPerElement, kIOSurfacePixelFormat] };
    let values: [&CFType; 4] = [w.as_ref(), h.as_ref(), bytes.as_ref(), format.as_ref()];
    let props = CFDictionary::<CFString, CFType>::from_slices(&keys, &values);
    unsafe { IOSurfaceRef::new(props.as_opaque()) }.ok_or_else(|| "IOSurfaceCreate failed".to_string())
}
