use anyhow::{Context, Result};
use log::debug;
use smithay_client_toolkit::{
    compositor::{CompositorState, Region, SurfaceData},
    reexports::protocols_wlr::layer_shell::v1::client::zwlr_layer_surface_v1,
    shell::{
        WaylandSurface,
        wlr_layer::{
            Anchor, KeyboardInteractivity, Layer, LayerShell, LayerSurface, LayerSurfaceData,
        },
    },
    shm::{Shm, slot::SlotPool},
};
use wayland_client::{
    Dispatch, QueueHandle,
    protocol::{wl_output, wl_shm, wl_surface},
};

use crate::render::LoadedImage;

pub struct OutputSurface {
    output: wl_output::WlOutput,
    layer_surface: LayerSurface,
    pool: SlotPool,
    width: u32,
    height: u32,
    scale_factor: i32,
    configured: bool,
}

impl OutputSurface {
    pub fn new<D>(
        output: wl_output::WlOutput,
        scale_factor: i32,
        compositor: &CompositorState,
        layer_shell: &LayerShell,
        shm: &Shm,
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

        let pool = SlotPool::new(4096, shm).context("Failed to create SlotPool")?;

        Ok(Self {
            output,
            layer_surface,
            pool,
            width: 0,
            height: 0,
            scale_factor: scale_factor.max(1),
            configured: false,
        })
    }

    pub fn configure(&mut self, width: u32, height: u32) {
        self.width = width;
        self.height = height;
        self.configured = true;
    }

    pub fn set_scale(&mut self, new_scale: i32) -> bool {
        let clamped = new_scale.max(1);
        if self.scale_factor != clamped {
            self.scale_factor = clamped;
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

    pub fn draw(&mut self, image: &LoadedImage) -> Result<()> {
        if !(self.configured && self.width > 0 && self.height > 0) {
            return Ok(());
        }

        let scale = self.scale_factor.max(1) as u32;
        let phys_w = self.width.saturating_mul(scale);
        let phys_h = self.height.saturating_mul(scale);
        let stride = phys_w
            .checked_mul(4)
            .with_context(|| format!("Buffer stride overflow for dimensions {phys_w}x{phys_h}"))?;

        let _ = self.layer_surface.set_buffer_scale(scale);

        let (buffer, canvas) = self
            .pool
            .create_buffer(
                phys_w as i32,
                phys_h as i32,
                stride as i32,
                wl_shm::Format::Xrgb8888,
            )
            .context("Failed to allocate SlotPool buffer")?;

        image
            .render_to_canvas(phys_w, phys_h, canvas)
            .context("Error rendering image to canvas")?;

        buffer
            .attach_to(self.layer_surface.wl_surface())
            .context("Failed to attach buffer to surface")?;

        self.layer_surface
            .wl_surface()
            .damage_buffer(0, 0, phys_w as i32, phys_h as i32);
        self.layer_surface.commit();

        debug!(
            "Presented frame on surface: {phys_w}x{phys_h} (scale {})",
            self.scale_factor
        );

        Ok(())
    }
}
