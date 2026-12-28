//! Unscoped management commands. Never open an engine during discovery.
mod adapters;
pub(crate) mod host;
mod kit;
mod manage;
mod receipt;
pub(crate) mod runtime;
pub(crate) mod transaction;
use runtime::Runtime;
mod wizard;
use anyhow::Result;
use clap::Parser;
use host::{Host, State, Target};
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
    #[arg(long)]
    json: bool,
}

pub async fn dispatch(args: &[OsString]) -> Option<ExitCode> {
    if args.get(1)?.to_str()? == "model-info" {
        if args.len() != 2 {
            eprintln!("Usage: hexmem model-info");
            return Some(ExitCode::from(2));
        }
        print!("{}", crate::blink::NOTICE);
        return Some(ExitCode::SUCCESS);
    }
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
    let action = args.get(1)?.to_str()?;
    if !matches!(action, "setup" | "doctor" | "uninstall") {
        return None;
    }
    let doctor = action == "doctor";
    let uninstall = action == "uninstall";
    let opts = match Setup::try_parse_from(args.iter().skip(1)) {
        Ok(opts) => opts,
        Err(e) => {
            let code = e.exit_code();
            let _ = e.print();
            return Some(ExitCode::from(code as u8));
        }
    };
    if opts.json && !opts.dry_run && !doctor {
        eprintln!("--json requires --dry-run or doctor");
        return Some(ExitCode::from(2));
    }
    Some(match run(opts, doctor, uninstall).await {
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

fn inventory(host: &Host, uninstall: bool) -> Result<Vec<Target>> {
    let mut rows = receipt::list(host)?;
    if uninstall {
        rows.retain(|t| t.state == State::Managed);
    }
    Ok(rows)
}

async fn run(opts: Setup, doctor: bool, uninstall: bool) -> Result<ExitCode> {
    let host = Host::discover()?;
    let mut rows = inventory(&host, uninstall)?;
    if doctor {
        let mut reports = Vec::new();
        for row in rows
            .iter()
            .filter(|t| matches!(t.state, State::Managed | State::Existing | State::Conflict))
        {
            reports.push(receipt::diagnose(&host, row).await);
        }
        let clean = reports.iter().all(|r| r.ok) && !host.data.join("pending.json").try_exists()?;
        if opts.json {
            println!(
                "{}",
                serde_json::json!({"ok":clean,"targets":reports,"recovery":host.data.join("pending.json").try_exists()?})
            )
        } else {
            println!(
                "HexMem {} · local connection check",
                env!("CARGO_PKG_VERSION")
            );
            if reports.is_empty() {
                println!("No configured agents. Run hexmem setup.")
            }
            if host.data.join("pending.json").try_exists()? {
                println!("Recover an unfinished change with hexmem setup.")
            }
            for r in &reports {
                println!("\n  {} · {}\n  {}", r.name, r.state, r.next);
            }
        }
        return Ok(if clean {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        });
    }
    if opts.dry_run {
        if opts.json {
            let targets:Vec<_>=rows.iter().map(|t|serde_json::json!({"name":t.label(),"id":t.id(),"status":t.state,"modes":t.modes()})).collect();
            println!(
                "{}",
                serde_json::json!({"version":env!("CARGO_PKG_VERSION"),"kit":kit::digests(),"embedding":crate::blink::descriptor(),"targets":targets})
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
    let mut term = Screen::new(opts.plain, rows.len());
    let mut state = Choices::default();
    if transaction::read_text(&host.data.join("pending.json"))?.is_some() {
        term.draw("HexMem found an interrupted installation. Restore the unfinished change?\n a Restore   Any other key Cancel")?;
        if wizard::confirm(&mut term)? != Nav::Next {
            return Ok(ExitCode::from(130));
        }
        let lock = transaction::acquire(&host)?;
        transaction::recover(&lock)?;
        rows = inventory(&host, uninstall)?;
    }
    if rows.is_empty() {
        println!("No managed connections. Nothing changed.");
        return Ok(ExitCode::SUCCESS);
    }
    let runtime = Runtime::preview(&std::env::current_exe()?, &host)?;
    while let Some(choices) = wizard::choose(&mut rows, &mut state, &mut term, uninstall)? {
        let mut view = String::from("\n HexMem  /  3 / 3   Review changes\n");
        let mut plans = Vec::new();
        let mut ok = true;
        for choice in &choices {
            match manage::plan(choice, &runtime, &host).await {
                Ok(plan) => plans.push(plan),
                Err(e) => {
                    ok = false;
                    view.push_str(&format!("\n  {} · skipped: {e}\n", choice.target.label()));
                }
            }
        }
        if plans.iter().any(|p| p.stage) {
            view.push_str(&format!(
                "\n  Runtime: {}\n  Search: keywords + offline Blink-8M INT8\n",
                runtime.path.display()
            ));
        }
        let mut details = String::new();
        for p in &plans {
            p.describe(&mut view, &mut details);
            ok &= p.ok;
        }
        if !plans.iter().any(|p| p.needs_lock()) {
            term.draw(&view)?;
            for plan in plans {
                println!("  {}: {}", plan.title, plan.next);
            }
            return Ok(if ok {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            });
        }
        match wizard::review(&mut term, &view, &details)? {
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
        let stage = plans.iter().any(|p| p.stage);
        if stage {
            runtime.stage(&host)?;
        }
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
        if stage {
            println!("\n  Reopen: {} setup", host.shown_command(&runtime.path));
        }
        return Ok(if ok {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        });
    }
    println!("Cancelled · no changes.");
    Ok(ExitCode::from(130))
}

pub(crate) fn writer_ready(host: &Host, binding: &crate::managed::Binding) -> bool {
    receipt::writer_ready(host, binding).is_ok()
}
