//! Unscoped management commands. Never open an engine during discovery.
pub(crate) mod host;
mod kit;
mod manage;
pub(crate) mod runtime;
pub(crate) mod transaction;
use runtime::Runtime;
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
    if args.get(1)?.to_str()? == "connect" {
        if args.len() != 4 || args[2] != "--binding" {
            eprintln!("Usage: hexmem connect --binding ID");
            return Some(ExitCode::from(2));
        }
        return Some(
            match crate::managed::serve(args[3].to_str().unwrap_or_default()).await {
                Ok(()) => ExitCode::SUCCESS,
                Err(e) => {
                    eprintln!("hexmem: {e:#}");
                    ExitCode::FAILURE
                }
            },
        );
    }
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
    if transaction::read_text(&host.data.join("pending.json"))?.is_some() {
        term.draw("HexMem found an interrupted installation. Restore the unfinished change?\n a Restore   Any other key Cancel")?;
        if wizard::confirm(&mut term)? != Nav::Next {
            return Ok(ExitCode::from(130));
        }
        let lock = transaction::acquire(&host)?;
        transaction::recover(&lock)?;
        rows = inventory(&host)?;
    }
    let runtime = Runtime::preview(&std::env::current_exe()?, &host)?;
    while let Some(choices) = wizard::choose(&mut rows, &mut state, &mut term, false)? {
        let mut view = format!(
            "\n HexMem  /  3 / 3   Review changes\n\n  Runtime: {}\n  Version: {}\n",
            runtime.path.display(),
            env!("CARGO_PKG_VERSION")
        );
        let plans = choices
            .iter()
            .map(|c| manage::plan(c, &runtime, &host))
            .collect::<Result<Vec<_>>>()?;
        for plan in &plans {
            plan.describe(&mut view);
        }
        view.push_str("\n  a Apply    b Back    Any other key Cancel");
        term.draw(&view)?;
        match wizard::confirm(&mut term)? {
            Nav::Next => {}
            Nav::Back => continue,
            Nav::Cancel => break,
        }
        term.finish();
        let lock = transaction::acquire(&host)?;
        anyhow::ensure!(
            !host.data.join("pending.json").try_exists()?,
            "unfinished change; rerun setup for recovery"
        );
        runtime.stage(&host)?;
        let mut ok = true;
        for plan in plans {
            match plan.apply(&lock, &host).await {
                Ok(()) => println!("  {}: {}", plan.title, plan.next),
                Err(e) => {
                    ok = false;
                    eprintln!("  {}: {e:#}", plan.title);
                    if host.data.join("pending.json").try_exists()? {
                        break;
                    }
                }
            }
        }
        println!("\n  Reopen: {} setup", host.shown_command(&runtime.path));
        return Ok(if ok {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        });
    }
    println!("Cancelled · no changes.");
    Ok(ExitCode::from(130))
}
