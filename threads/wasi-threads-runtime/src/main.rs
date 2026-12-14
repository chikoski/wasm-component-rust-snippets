use std::fs::File;
use std::io::Read;

use crate::cli::Cli;
use crate::runtime::ModuleRuntime;
use clap::Parser;
use runtime::CommandRuntime;

mod cli;
mod runtime;

#[tokio::main]
async fn main() {
    let cli = Cli::parse();

    match try_run(&cli).await {
        Ok(_) => (),
        Err(e) => {
            eprintln!("{e:?}");
            std::process::exit(1);
        }
    }
}

fn is_component_file(path: &str) -> anyhow::Result<bool> {
    let mut file = File::open(path)?;
    let mut header = [0u8; 8];
    if file.read_exact(&mut header).is_err() {
        return Ok(false);
    }
    Ok(&header[0..4] == b"\0asm" && header[4..8] == [0x0d, 0x00, 0x01, 0x00])
}

async fn try_run(cli: &Cli) -> anyhow::Result<()> {
    if is_component_file(&cli.filename)? {
        CommandRuntime::try_run(cli).await
    } else {
        ModuleRuntime::try_run(cli).await
    }
}