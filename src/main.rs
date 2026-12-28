mod cli;
mod render;
mod wayland;

use std::sync::Arc;

use anyhow::Context;
use calloop::EventLoop;
use calloop::signals::{Signal, Signals};
use clap::Parser;
use log::info;
use smithay_client_toolkit::reexports::calloop_wayland_source::WaylandSource;
use wayland_client::Connection;
use wayland_client::globals::registry_queue_init;

use crate::cli::Args;
use crate::render::LoadedImage;
use crate::wayland::AppState;

fn main() -> anyhow::Result<()> {
    // 2. Initialize logging with env_logger so info logs appear by default and RUST_LOG overrides them.
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();

    // 3. Parse CLI args via Args::parse().
    let args = Args::parse();

    // 4. Pre-load image into Arc<LoadedImage> via LoadedImage::load(&args.image) with context, logging loaded dimensions (image.width x image.height).
    let loaded = LoadedImage::load(&args.image)
        .with_context(|| format!("Failed to load wallpaper image: {}", args.image.display()))?;
    info!(
        "Loaded image {} ({}x{})",
        args.image.display(),
        loaded.width,
        loaded.height
    );
    let image = Arc::new(loaded);

    // 5. Connect to Wayland via Connection::connect_to_env() with helpful context (Is WAYLAND_DISPLAY set?).
    let conn = Connection::connect_to_env()
        .context("Failed to connect to Wayland compositor. Is WAYLAND_DISPLAY set?")?;

    // 6. Initialize registry and event queue: let (globals, mut event_queue) = registry_queue_init::<AppState>(&conn)?; and let qh = event_queue.handle();.
    let (globals, mut event_queue) = registry_queue_init::<AppState>(&conn)
        .context("Failed to initialize Wayland registry and event queue")?;
    let qh = event_queue.handle();

    // 7. Create AppState::new(&globals, &qh, image, args) with helpful context (noting zwlr_layer_shell_v1 is required and GNOME is unsupported).
    let mut app_state = AppState::new(&globals, &qh, image, args).context(
        "Failed to initialize application state. Note: zwlr_layer_shell_v1 is required (GNOME is unsupported)",
    )?;

    // 8. Perform initial event_queue.roundtrip(&mut app_state).context("Initial Wayland roundtrip failed")?;.
    event_queue
        .roundtrip(&mut app_state)
        .context("Initial Wayland roundtrip failed")?;

    // 9. Create EventLoop::<AppState>::try_new()?, insert WaylandSource::new(conn, event_queue).insert(loop_handle.clone()) (mapping e.error to anyhow::anyhow!), and insert Signals::new(&[Signal::SIGINT, Signal::SIGTERM])? setting state.exit = true on signal receipt.
    let mut event_loop =
        EventLoop::<AppState>::try_new().context("Failed to create calloop event loop")?;
    let loop_handle = event_loop.handle();

    WaylandSource::new(conn, event_queue)
        .insert(loop_handle.clone())
        .map_err(|e| {
            anyhow::anyhow!(
                "Failed to insert Wayland source into event loop: {}",
                e.error
            )
        })?;

    let signals = Signals::new(&[Signal::SIGINT, Signal::SIGTERM])
        .context("Failed to create signal listener for SIGINT and SIGTERM")?;
    loop_handle
        .insert_source(signals, |signal, _, state| {
            info!(
                "Received signal {:?}, initiating graceful shutdown...",
                signal.signal()
            );
            state.exit = true;
        })
        .map_err(|e| {
            anyhow::anyhow!(
                "Failed to insert signal source into event loop: {}",
                e.error
            )
        })?;

    // 10. Run while !app_state.exit { event_loop.dispatch(None, &mut app_state)?; } and log clean exit.
    info!("Entering event loop...");
    while !app_state.exit {
        event_loop
            .dispatch(None, &mut app_state)
            .context("Event loop dispatch failed")?;
    }

    info!("bgEasyLax daemon exited cleanly");
    Ok(())
}
