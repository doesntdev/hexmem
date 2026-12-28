//! Unscoped management commands. Never open an engine during discovery.
mod kit;
use clap::Parser;
use std::{
    ffi::OsString,
    io::{self, IsTerminal},
    process::ExitCode,
};

#[derive(Parser)]
#[command(
    name = "hexmem setup",
    about = "Connect local agents to private HexMem memory"
)]
struct Setup {
    /// Show inventory only. No files or grants are created.
    #[arg(long)]
    dry_run: bool,
    /// Machine-readable inventory and checksums of the embedded agent kit.
    #[arg(long, requires = "dry_run")]
    json: bool,
}

pub async fn dispatch(args: &[OsString]) -> Option<ExitCode> {
    if args.get(1)?.to_str()? != "setup" {
        return None;
    }
    let opts = match Setup::try_parse_from(args.iter().skip(1)) {
        Ok(opts) => opts,
        Err(e) => {
            let code = e.exit_code();
            let _ = e.print();
            return Some(ExitCode::from(code as u8));
        }
    };
    if opts.dry_run {
        if opts.json {
            println!(
                "{}",
                serde_json::json!({"version":env!("CARGO_PKG_VERSION"),"kit":kit::digests()})
            );
        } else {
            println!(
                "HexMem {} · {} embedded agent files · no changes",
                env!("CARGO_PKG_VERSION"),
                kit::files().len()
            );
        }
        return Some(ExitCode::SUCCESS);
    }
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        eprintln!(
            "Open an interactive terminal to run hexmem setup, or use hexmem setup --dry-run."
        );
        return Some(ExitCode::from(2));
    }
    println!(
        "HexMem {} · {} embedded agent files",
        env!("CARGO_PKG_VERSION"),
        kit::files().len()
    );
    Some(ExitCode::SUCCESS)
}
