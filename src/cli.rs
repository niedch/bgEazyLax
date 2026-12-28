use clap::Parser;
use std::path::PathBuf;

#[derive(Parser, Debug, Clone, PartialEq, Eq)]
pub struct Args {
    #[arg(short, long)]
    pub image: PathBuf,

    #[arg(short, long)]
    pub output: Option<String>,
}
