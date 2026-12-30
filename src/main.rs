mod cli;
mod render;
mod wayland;

use std::sync::Arc;
use anyhow::Context;
use calloop::EventLoop;
use calloop::signals::{Signal, Signals};
use log::info;
use smithay_client_toolkit::reexports::calloop_wayland_source::WaylandSource;
use wayland_client::Connection;
use wayland_client::globals::registry_queue_init;

use crate::cli::{Cli, Command, DaemonArgs};
use clap::Parser;
use crate::render::LoadedImage;
use crate::wayland::AppState;

fn main() -> anyhow::Result<()> {
    env_logger::init();
    let cli = Cli::parse();

    match cli.command {
        Command::Daemon(daemon_args) => daemon(daemon_args),
        Command::Dmenu(_dmenu_args) => todo!(),
        Command::Gui(_gui_args) => todo!(),
    }

}

fn daemon(daemon_args: DaemonArgs) -> anyhow::Result<()> {
    let loaded = LoadedImage::load(&daemon_args.image.as_path())
        .with_context(|| format!("Failed to load wallpaper image: {}", daemon_args.image.display()))?;
    info!(
        "Loaded image {} ({}x{})",
        daemon_args.image.display(),
        loaded.width,
        loaded.height
    );
    let image = Arc::new(loaded);

    let conn = Connection::connect_to_env()
        .context("Failed to connect to Wayland compositor. Is WAYLAND_DISPLAY set?")?;

    let (globals, mut event_queue) = registry_queue_init::<AppState>(&conn)
        .context("Failed to initialize Wayland registry and event queue")?;
    let qh = event_queue.handle();

    let mut app_state = AppState::new(&globals, &qh, image, daemon_args)
        .context("Failed to initialize application state. Note: zwlr_layer_shell_v1 is required (GNOME is unsupported)")?;

    event_queue
        .roundtrip(&mut app_state)
        .context("Initial Wayland roundtrip failed")?;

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
    info!("Entering event loop...");

    while !app_state.exit {
        event_loop
            .dispatch(None, &mut app_state)
            .context("Event loop dispatch failed")?;
    }

    info!("bgEasyLax daemon exited cleanly");
    Ok(())
}
