use clap::{Subcommand, Parser};
use std::path::PathBuf;

#[derive(Parser, Debug)]
#[command(name = "hyprLachs", version, about = "Wayland wallpaper daemon")]
pub struct Cli {
    /// Path to config file (usable before or after the subcommand)
    #[arg(short, long, global = true)]
    pub config: Option<PathBuf>,

    /// Path to the daemon IPC socket (useful once you add client commands)
    #[arg(long, global = true)]
    pub socket: Option<PathBuf>,

    #[command(subcommand)]
    pub command: Command,
}

#[derive(Subcommand, Debug)]
pub enum Command {
    Daemon(DaemonArgs),
    Dmenu(DMenuArgs),
    Gui(GuiArgs),
}

#[derive(Parser, Debug, Clone, PartialEq, Eq)]
pub struct DaemonArgs {
    #[arg(short, long)]
    pub output: Option<String>,

    #[arg(short, long)]
    pub image: PathBuf,
}

#[derive(Parser, Debug, Clone, PartialEq, Eq)]
pub struct DMenuArgs {
    #[arg(short, long)]
    pub backgrounds: Option<Vec<String>>,
}

#[derive(Parser, Debug, Clone, PartialEq, Eq)]
pub struct GuiArgs { }
