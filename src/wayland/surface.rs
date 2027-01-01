use std::ptr::NonNull;

use anyhow::{Context, Result};
use log::debug;
use raw_window_handle::{
    RawDisplayHandle, RawWindowHandle, WaylandDisplayHandle, WaylandWindowHandle,
};
use smithay_client_toolkit::{
    compositor::{CompositorState, Region, SurfaceData},
    reexports::protocols_wlr::layer_shell::v1::client::zwlr_layer_surface_v1,
    shell::{
        WaylandSurface,
        wlr_layer::{
            Anchor, KeyboardInteractivity, Layer, LayerShell, LayerSurface, LayerSurfaceData,
        },
    },
};
use wayland_client::{
    Connection, Dispatch, Proxy, QueueHandle,
    protocol::{wl_output, wl_surface},
};

use crate::{gpu::gpu::GpuContext, image::LoadedImage};

pub struct OutputSurface {
    // Drop order is critical: wgpu::Surface must be dropped before LayerSurface/wl_surface.
    surface: wgpu::Surface<'static>,
    layer_surface: LayerSurface,
    output: wl_output::WlOutput,
    width: u32,
    height: u32,
    scale_factor: i32,
    configured: bool,
    needs_reconfigure: bool,
    surface_format: Option<wgpu::TextureFormat>,
}

impl OutputSurface {
    pub fn new<D>(
        instance: &wgpu::Instance,
        conn: &Connection,
        output: wl_output::WlOutput,
        scale_factor: i32,
        compositor: &CompositorState,
        layer_shell: &LayerShell,
        qh: &QueueHandle<D>,
    ) -> Result<Self>
    where
        D: Dispatch<wl_surface::WlSurface, SurfaceData<()>>
            + Dispatch<zwlr_layer_surface_v1::ZwlrLayerSurfaceV1, LayerSurfaceData>
            + 'static,
    {
        let wl_surface = compositor.create_surface(qh);

        let region = Region::new(compositor).ok();
        if let Some(ref r) = region {
            wl_surface.set_input_region(Some(r.wl_region()));
        }

        let layer_surface = layer_shell.create_layer_surface(
            qh,
            wl_surface,
            Layer::Background,
            Some("hyprlachs-wallpaper"),
            Some(&output),
        );

        layer_surface.set_anchor(Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT);
        layer_surface.set_exclusive_zone(-1);
        layer_surface.set_keyboard_interactivity(KeyboardInteractivity::None);
        layer_surface.set_size(0, 0);

        layer_surface.commit();
        drop(region);

        let display_ptr = NonNull::new(conn.backend().display_ptr() as *mut std::ffi::c_void)
            .context("Wayland display pointer is null")?;
        let display_handle = RawDisplayHandle::Wayland(WaylandDisplayHandle::new(display_ptr));

        let surface_ptr =
            NonNull::new(layer_surface.wl_surface().id().as_ptr() as *mut std::ffi::c_void)
                .context("Wayland surface pointer is null")?;
        let window_handle = RawWindowHandle::Wayland(WaylandWindowHandle::new(surface_ptr));

        // SAFETY: The Wayland display and surface pointers remain valid for
        // the lifetime of `wgpu::Surface<'static>`:
        // - `OutputSurface` drops `surface` before `layer_surface`.
        // - `AppState` drops `surfaces` before `gpu`.
        // - `daemon()` drops `app_state` before `event_loop`/`conn`.
        let surface: wgpu::Surface<'static> = unsafe {
            instance.create_surface_unsafe(wgpu::SurfaceTargetUnsafe::RawHandle {
                raw_display_handle: Some(display_handle),
                raw_window_handle: window_handle,
            })
        }
        .context("Failed to create wgpu surface")?;

        Ok(Self {
            surface,
            layer_surface,
            output,
            width: 0,
            height: 0,
            scale_factor: scale_factor.max(1),
            configured: false,
            needs_reconfigure: true,
            surface_format: None,
        })
    }

    pub fn configure(&mut self, width: u32, height: u32) {
        if self.width != width || self.height != height {
            self.width = width;
            self.height = height;
            self.needs_reconfigure = true;
        }
        self.configured = true;
    }

    pub fn set_scale(&mut self, new_scale: i32) -> bool {
        let clamped = new_scale.max(1);
        if self.scale_factor != clamped {
            self.scale_factor = clamped;
            self.needs_reconfigure = true;
            true
        } else {
            false
        }
    }

    pub fn is_configured(&self) -> bool {
        self.configured
    }

    pub fn matches_output(&self, output: &wl_output::WlOutput) -> bool {
        self.output == *output
    }

    pub fn matches_layer_surface(&self, layer: &LayerSurface) -> bool {
        self.layer_surface == *layer
    }

    pub fn matches_surface(&self, surface: &wl_surface::WlSurface) -> bool {
        self.layer_surface.wl_surface() == surface
    }

    fn reconfigure_surface(
        &mut self,
        gpu: &GpuContext,
        phys_w: u32,
        phys_h: u32,
    ) -> Result<wgpu::TextureFormat> {
        let adapter = gpu.adapter().context("GPU adapter not available")?;
        let device = gpu.device().context("GPU device not available")?;

        let caps = self.surface.get_capabilities(adapter);

        let format = caps
            .formats
            .iter()
            .copied()
            .find(|f| f.has_srgb_suffix())
            .or_else(|| caps.formats.first().copied())
            .context("Surface reported no supported formats")?;

        let present_mode = wgpu::PresentMode::Fifo;

        let alpha_mode = if caps.alpha_modes.contains(&wgpu::CompositeAlphaMode::Opaque) {
            wgpu::CompositeAlphaMode::Opaque
        } else {
            wgpu::CompositeAlphaMode::Auto
        };

        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            width: phys_w,
            height: phys_h,
            present_mode,
            desired_maximum_frame_latency: 1,
            alpha_mode,
            view_formats: vec![],
            color_space: wgpu::SurfaceColorSpace::Auto,
        };

        self.surface.configure(device, &config);
        self.surface_format = Some(format);
        self.needs_reconfigure = false;

        Ok(format)
    }

    pub fn draw(
        &mut self,
        gpu: &mut GpuContext,
        image: &LoadedImage,
        compositor: &CompositorState,
    ) -> Result<()> {
        if !(self.configured && self.width > 0 && self.height > 0) {
            return Ok(());
        }

        gpu.ensure_initialized(&self.surface, image)?;

        let scale = self.scale_factor.max(1) as u32;
        let phys_w = self.width.saturating_mul(scale);
        let phys_h = self.height.saturating_mul(scale);

        let mut format = if self.needs_reconfigure || self.surface_format.is_none() {
            self.reconfigure_surface(gpu, phys_w, phys_h)?
        } else {
            self.surface_format.context("Surface format not available")?
        };

        let _ = self.layer_surface.set_buffer_scale(scale);

        if let Ok(region) = Region::new(compositor) {
            region.add(0, 0, self.width as i32, self.height as i32);
            self.layer_surface
                .wl_surface()
                .set_opaque_region(Some(region.wl_region()));
        }

        let surface_texture = match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(frame) => frame,
            wgpu::CurrentSurfaceTexture::Suboptimal(frame) => {
                self.needs_reconfigure = true;
                frame
            }
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                debug!("Surface texture outdated or lost, reconfiguring and retrying");
                format = self.reconfigure_surface(gpu, phys_w, phys_h)?;
                match self.surface.get_current_texture() {
                    wgpu::CurrentSurfaceTexture::Success(frame) => frame,
                    wgpu::CurrentSurfaceTexture::Suboptimal(frame) => {
                        self.needs_reconfigure = true;
                        frame
                    }
                    wgpu::CurrentSurfaceTexture::Timeout => {
                        debug!("Surface get_current_texture timed out after reconfigure");
                        return Ok(());
                    }
                    wgpu::CurrentSurfaceTexture::Occluded => {
                        debug!("Surface is occluded after reconfigure");
                        return Ok(());
                    }
                    wgpu::CurrentSurfaceTexture::Outdated
                    | wgpu::CurrentSurfaceTexture::Lost
                    | wgpu::CurrentSurfaceTexture::Validation => {
                        anyhow::bail!("Failed to acquire surface texture after reconfigure");
                    }
                }
            }
            wgpu::CurrentSurfaceTexture::Timeout => {
                debug!("Surface get_current_texture timed out");
                return Ok(());
            }
            wgpu::CurrentSurfaceTexture::Occluded => {
                debug!("Surface is occluded");
                return Ok(());
            }
            wgpu::CurrentSurfaceTexture::Validation => {
                anyhow::bail!("Validation error during get_current_texture");
            }
        };

        let view = surface_texture
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());

        gpu.render(&view, format)?;

        gpu.queue()
            .context("GPU queue not available")?
            .present(surface_texture);

        debug!(
            "Presented frame on surface: {phys_w}x{phys_h} (scale {})",
            self.scale_factor
        );

        Ok(())
    }
}
