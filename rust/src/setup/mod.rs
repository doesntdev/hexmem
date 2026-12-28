//! Unscoped management commands. Never open an engine during discovery.
pub(crate) mod host;
mod kit;
mod wizard;
use anyhow::Result;
use clap::Parser;
use host::{Client, Host, Target};
use std::{
    ffi::OsString,
    io::{self, IsTerminal},
    process::ExitCode,
};
use wizard::{Choices, Nav, Screen, Terminal};

#[derive(Parser)]
#[command(
    name = "hexmem setup",
    about = "Connect local agents to private HexMem memory"
)]
struct Setup {
    /// Numbered choices instead of cursor keys.
    #[arg(long)]
    plain: bool,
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
    Some(match run(opts).await {
        Ok(code) => code,
        Err(err)
            if err.downcast_ref::<io::Error>().is_some_and(|e| {
                matches!(
                    e.kind(),
                    io::ErrorKind::Interrupted | io::ErrorKind::UnexpectedEof
                )
            }) =>
        {
            ExitCode::from(130)
        }
        Err(err) => {
            eprintln!("hexmem: {err:#}");
            ExitCode::FAILURE
        }
    })
}

fn inventory(host: &Host) -> Result<Vec<Target>> {
    Ok(vec![
        Target::new(Client::Manual, host.data.clone()),
        Target::new(Client::Cli, host.data.clone()),
    ])
}

async fn run(opts: Setup) -> Result<ExitCode> {
    let host = Host::discover()?;
    let mut rows = inventory(&host)?;
    if opts.dry_run {
        if opts.json {
            let targets:Vec<_>=rows.iter().map(|t|serde_json::json!({"name":t.label(),"id":t.id(),"status":t.state,"modes":t.modes()})).collect();
            println!(
                "{}",
                serde_json::json!({"version":env!("CARGO_PKG_VERSION"),"kit":kit::digests(),"targets":targets})
            );
        } else {
            println!("HexMem {} · no changes", env!("CARGO_PKG_VERSION"));
            for target in rows {
                println!("  {:<28} {}", target.label(), target.state.label());
            }
        }
        return Ok(ExitCode::SUCCESS);
    }
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        eprintln!(
            "Open an interactive terminal to run hexmem setup, or use hexmem setup --dry-run."
        );
        return Ok(ExitCode::from(2));
    }
    let mut term = Screen::new(opts.plain);
    let mut state = Choices::default();
    while let Some(choices) = wizard::choose(&mut rows, &mut state, &mut term, false)? {
        let mut view = String::from("\n HexMem  /  3 / 3   Review changes\n");
        for row in &choices {
            view.push_str(&format!(
                "\n  {} · {:?}\n",
                row.target.label(),
                row.operation
            ));
        }
        view.push_str("\n  b Back   Esc Cancel");
        term.draw(&view)?;
        if wizard::confirm(&mut term)? != Nav::Back {
            break;
        }
    }
    println!("Cancelled · no changes.");
    Ok(ExitCode::from(130))
}
