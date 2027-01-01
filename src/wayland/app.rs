use std::sync::Arc;

use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState},
    delegate_dispatch2, delegate_registry,
    output::{OutputHandler, OutputState},
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
    shell::wlr_layer::{LayerShell, LayerShellHandler, LayerSurface, LayerSurfaceConfigure},
};
use wayland_client::{
    Connection, QueueHandle,
    globals::GlobalList,
    protocol::{wl_output, wl_surface},
};

use crate::cli::DaemonArgs;
use crate::gpu::GpuContext;
use crate::render::LoadedImage;

use super::OutputSurface;

/// Central application state holding Wayland globals, output tracking, and image data.
pub struct AppState {
    pub registry_state: RegistryState,
    pub output_state: OutputState,
    pub compositor_state: CompositorState,
    pub layer_shell: LayerShell,
    // Drop order is critical: all wgpu::Surfaces in `surfaces` must be dropped
    // before `gpu` (GpuContext) is dropped, because wgpu surfaces reference
    // GPU resources owned by GpuContext. Rust drops fields in declaration order.
    pub surfaces: Vec<OutputSurface>,
    pub gpu: GpuContext,
    pub image: Arc<LoadedImage>,
    pub args: DaemonArgs,
    pub exit: bool,
}

impl AppState {
    pub fn new(
        globals: &GlobalList,
        qh: &QueueHandle<Self>,
        gpu: GpuContext,
        image: Arc<LoadedImage>,
        args: DaemonArgs,
    ) -> Result<Self, anyhow::Error> {
        let registry_state = RegistryState::new(globals);
        let output_state = OutputState::new(globals, qh);
        let compositor_state = CompositorState::bind(globals, qh)?;
        let layer_shell = LayerShell::bind(globals, qh)?;

        Ok(Self {
            registry_state,
            output_state,
            compositor_state,
            layer_shell,
            surfaces: Vec::new(),
            gpu,
            image,
            args,
            exit: false,
        })
    }

    pub fn render_surface(&mut self, idx: usize) {
        let Some(surf) = self.surfaces.get_mut(idx) else {
            return;
        };

        if let Err(e) = surf.draw(&mut self.gpu, &self.image, &self.compositor_state) {
            log::error!("Failed to draw surface: {e:?}");
        }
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

impl OutputHandler for AppState {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.output_state
    }

    fn new_output(
        &mut self,
        conn: &Connection,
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

        if self.surfaces.iter().any(|s| s.matches_output(&output)) {
            log::debug!(
                "Output {:?} already has an active surface; skipping",
                info.name
            );
            return;
        }

        log::info!("Creating wallpaper surface for output: {:?}", info.name);

        match OutputSurface::new(
            self.gpu.instance(),
            conn,
            output,
            info.scale_factor,
            &self.compositor_state,
            &self.layer_shell,
            qh,
        ) {
            Ok(surf) => self.surfaces.push(surf),
            Err(e) => log::error!("Failed to create OutputSurface for {:?}: {e:?}", info.name),
        }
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

        let Some(idx) = self.surfaces.iter().position(|s| s.matches_output(&output)) else {
            return;
        };

        if self.surfaces[idx].set_scale(info.scale_factor) {
            log::info!(
                "Scale factor changed for output {:?} to {}",
                info.name,
                info.scale_factor
            );
            if self.surfaces[idx].is_configured() {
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
        self.surfaces.retain(|s| !s.matches_output(&output));
    }
}

impl LayerShellHandler for AppState {
    fn closed(&mut self, _conn: &Connection, _qh: &QueueHandle<Self>, layer: &LayerSurface) {
        log::info!("Layer surface closed by compositor");
        self.surfaces.retain(|s| !s.matches_layer_surface(layer));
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

        let Some(idx) = self
            .surfaces
            .iter()
            .position(|s| s.matches_layer_surface(layer))
        else {
            return;
        };

        self.surfaces[idx].configure(logical_w, logical_h);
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
            .position(|s| s.matches_surface(surface))
        else {
            return;
        };

        if self.surfaces[idx].set_scale(new_factor) {
            log::info!("Surface scale factor changed to {new_factor}");
            if self.surfaces[idx].is_configured() {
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
