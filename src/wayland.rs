use std::sync::Arc;

use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState, Region},
    delegate_dispatch2, delegate_registry,
    output::{OutputHandler, OutputState},
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
    shell::{
        wlr_layer::{
            Anchor, KeyboardInteractivity, Layer, LayerShell, LayerShellHandler, LayerSurface,
            LayerSurfaceConfigure,
        },
        WaylandSurface,
    },
    shm::{slot::SlotPool, Shm, ShmHandler},
};
use wayland_client::{
    globals::GlobalList,
    protocol::{wl_output, wl_shm, wl_surface},
    Connection, QueueHandle,
};

use crate::cli::Args;
use crate::render::LoadedImage;

/// Represents an active wallpaper surface for a specific physical monitor.
pub struct OutputSurface {
    pub output: wl_output::WlOutput,
    pub layer_surface: LayerSurface,
    pub pool: SlotPool,
    pub width: u32,
    pub height: u32,
    pub scale_factor: i32,
    pub configured: bool,
}

/// Central application state holding Wayland globals, output tracking, and image data.
pub struct AppState {
    pub registry_state: RegistryState,
    pub output_state: OutputState,
    pub compositor_state: CompositorState,
    pub shm: Shm,
    pub layer_shell: LayerShell,
    pub surfaces: Vec<OutputSurface>,
    pub image: Arc<LoadedImage>,
    pub args: Args,
    pub exit: bool,
}

impl AppState {
    pub fn new(
        globals: &GlobalList,
        qh: &QueueHandle<Self>,
        image: Arc<LoadedImage>,
        args: Args,
    ) -> Result<Self, anyhow::Error> {
        let registry_state = RegistryState::new(globals);
        let output_state = OutputState::new(globals, qh);
        let compositor_state = CompositorState::bind(globals, qh)?;
        let shm = Shm::bind(globals, qh)?;
        let layer_shell = LayerShell::bind(globals, qh)?;

        Ok(Self {
            registry_state,
            output_state,
            compositor_state,
            shm,
            layer_shell,
            surfaces: Vec::new(),
            image,
            args,
            exit: false,
        })
    }

    pub fn render_surface(&mut self, idx: usize) {
        let image = Arc::clone(&self.image);
        let Some(surf) = self.surfaces.get_mut(idx) else {
            return;
        };

        if !(surf.configured && surf.width > 0 && surf.height > 0) {
            return;
        }

        let phys_w = surf.width.saturating_mul(surf.scale_factor as u32);
        let phys_h = surf.height.saturating_mul(surf.scale_factor as u32);
        let Some(stride) = phys_w.checked_mul(4) else {
            log::error!("Buffer stride overflow for dimensions {phys_w}x{phys_h}");
            return;
        };

        let _ = surf.layer_surface.set_buffer_scale(surf.scale_factor as u32);

        let (buffer, canvas) = match surf.pool.create_buffer(
            phys_w as i32,
            phys_h as i32,
            stride as i32,
            wl_shm::Format::Xrgb8888,
        ) {
            Ok(res) => res,
            Err(e) => {
                log::error!("Failed to allocate SlotPool buffer: {e:?}");
                return;
            }
        };

        if let Err(e) = image.render_to_canvas(phys_w, phys_h, canvas) {
            log::error!("Error rendering image to canvas: {e:?}");
            return;
        }

        if let Err(e) = buffer.attach_to(surf.layer_surface.wl_surface()) {
            log::error!("Failed to attach buffer to surface: {e:?}");
            return;
        }

        surf.layer_surface
            .wl_surface()
            .damage_buffer(0, 0, phys_w as i32, phys_h as i32);
        surf.layer_surface.commit();

        log::debug!(
            "Presented frame on surface: {phys_w}x{phys_h} (scale {})",
            surf.scale_factor
        );
    }
}

delegate_dispatch2!(AppState);
delegate_registry!(AppState);

impl ProvidesRegistryState for AppState {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry_state
    }
    registry_handlers![OutputState];
}

impl ShmHandler for AppState {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

impl OutputHandler for AppState {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.output_state
    }

    fn new_output(
        &mut self,
        _conn: &Connection,
        qh: &QueueHandle<Self>,
        output: wl_output::WlOutput,
    ) {
        let Some(info) = self.output_state.info(&output) else {
            return;
        };

        if let Some(target) = &self.args.output
            && info.name.as_deref() != Some(target.as_str())
        {
            log::debug!(
                "Skipping monitor '{:?}' (does not match target '{}')",
                info.name,
                target
            );
            return;
        }

        if self.surfaces.iter().any(|s| s.output == output) {
            log::debug!("Output {:?} already has an active surface; skipping", info.name);
            return;
        }

        log::info!("Creating wallpaper surface for output: {:?}", info.name);

        let wl_surface = self.compositor_state.create_surface(qh);

        let region = Region::new(&self.compositor_state).ok();
        if let Some(ref r) = region {
            wl_surface.set_input_region(Some(r.wl_region()));
        }

        let layer_surface = self.layer_shell.create_layer_surface(
            qh,
            wl_surface,
            Layer::Background,
            Some("bgeazylax-wallpaper"),
            Some(&output),
        );

        layer_surface.set_anchor(Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT);
        layer_surface.set_exclusive_zone(-1);
        layer_surface.set_keyboard_interactivity(KeyboardInteractivity::None);
        layer_surface.set_size(0, 0);

        layer_surface.commit();
        drop(region);

        let pool = match SlotPool::new(4096, &self.shm) {
            Ok(pool) => pool,
            Err(e) => {
                log::error!("Failed to create SlotPool: {e:?}");
                return;
            }
        };

        self.surfaces.push(OutputSurface {
            output,
            layer_surface,
            pool,
            width: 0,
            height: 0,
            scale_factor: info.scale_factor.max(1),
            configured: false,
        });
    }

    fn update_output(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        output: wl_output::WlOutput,
    ) {
        let Some(info) = self.output_state.info(&output) else {
            return;
        };

        let Some(idx) = self.surfaces.iter().position(|s| s.output == output) else {
            return;
        };

        let new_scale = info.scale_factor.max(1);
        if self.surfaces[idx].scale_factor != new_scale {
            log::info!(
                "Scale factor changed for output {:?} to {new_scale}",
                info.name
            );
            self.surfaces[idx].scale_factor = new_scale;
            if self.surfaces[idx].configured {
                self.render_surface(idx);
            }
        }
    }

    fn output_destroyed(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        output: wl_output::WlOutput,
    ) {
        log::info!("Output destroyed; tearing down associated wallpaper surface");
        self.surfaces.retain(|s| s.output != output);
    }
}

impl LayerShellHandler for AppState {
    fn closed(&mut self, _conn: &Connection, _qh: &QueueHandle<Self>, layer: &LayerSurface) {
        log::info!("Layer surface closed by compositor");
        self.surfaces.retain(|s| s.layer_surface != *layer);
    }

    fn configure(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        layer: &LayerSurface,
        configure: LayerSurfaceConfigure,
        _serial: u32,
    ) {
        let (logical_w, logical_h) = configure.new_size;

        if logical_w == 0 || logical_h == 0 {
            log::warn!("Received (0, 0) configure event; deferring render");
            return;
        }

        let Some(idx) = self.surfaces.iter().position(|s| s.layer_surface == *layer) else {
            return;
        };

        self.surfaces[idx].width = logical_w;
        self.surfaces[idx].height = logical_h;
        self.surfaces[idx].configured = true;

        self.render_surface(idx);
    }
}

impl CompositorHandler for AppState {
    fn scale_factor_changed(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        surface: &wl_surface::WlSurface,
        new_factor: i32,
    ) {
        let Some(idx) = self
            .surfaces
            .iter()
            .position(|s| s.layer_surface.wl_surface() == surface)
        else {
            return;
        };

        let new_scale = new_factor.max(1);
        if self.surfaces[idx].scale_factor != new_scale {
            log::info!("Surface scale factor changed to {new_scale}");
            self.surfaces[idx].scale_factor = new_scale;
            if self.surfaces[idx].configured {
                self.render_surface(idx);
            }
        }
    }

    fn transform_changed(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        _new_transform: wl_output::Transform,
    ) {
    }

    fn frame(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        _time: u32,
    ) {
    }

    fn surface_enter(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        _output: &wl_output::WlOutput,
    ) {
    }

    fn surface_leave(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        _output: &wl_output::WlOutput,
    ) {
    }
}
