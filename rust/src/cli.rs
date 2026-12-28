use crate::{
    mcp,
    tools::{Session, catalog},
};
use clap::Parser;
use hexmem::{Config, Engine, Error, Result, Rights};
use std::{
    io::{self, Read},
    path::PathBuf,
};

#[derive(Parser)]
#[command(
    version,
    about = "HexMem, preserve understanding.",
    after_help = "Management: hexmem setup [--dry-run [--json]], doctor [--json], uninstall (no root or scope). Scoped commands: init, mcp, hermes-mcp (Linux), serve, export, restore, observe, verify, forget, purge, tools, capture-policy, source-event, project-open, task-start, capture, accept, review, retry-learning, jobs, index, stage, activate, resolve-job, remember, revise, search, recall, resolve, explain, inspect, link, context, expand, contextualize. Tool commands accept one JSON object on stdin."
)]
struct Options {
    /// Host-controlled data directory. Must be private on Unix.
    #[arg(long)]
    root: PathBuf,
    /// One project per session, never chosen by tool input.
    #[arg(long)]
    scope: String,
    /// Explicit local word vector file. Never downloaded or inferred.
    #[arg(long)]
    embeddings: Option<PathBuf>,
    #[arg(long)]
    snapshot: Option<PathBuf>,
    #[arg(long)]
    destination: Option<PathBuf>,
    /// HTTP only. The default asks the OS for a free loopback port.
    #[arg(long, default_value_t = 0)]
    port: u16,
    operation: String,
}

pub async fn run() -> Result<()> {
    let options = Options::parse();
    let scope = options.scope;
    if scope.trim().is_empty() || scope.len() > 256 {
        return Err(Error::Invalid("invalid scope"));
    }
    if options.operation == "tools" {
        println!("{}", catalog());
        return Ok(());
    }
    if options.operation != "init" && !options.root.join("hexmem.db").is_file() {
        return Err(Error::Invalid("run init first"));
    }
    if options.operation == "hermes-mcp" {
        if options.embeddings.is_some()
            || options.destination.is_some()
            || options.snapshot.is_some()
            || options.port != 0
        {
            return Err(Error::Invalid(
                "Hermes transport accepts only root and scope",
            ));
        }
        #[cfg(target_os = "linux")]
        return crate::hermes::serve(options.root, scope).await;
        #[cfg(not(target_os = "linux"))]
        return Err(Error::Invalid("Hermes shared stdio requires Linux"));
    }
    let engine = Engine::open(Config::new(&options.root)).await?;
    let actor = engine.principal("local-agent")?;
    if options.operation == "init" {
        engine
            .set_grant(&engine.owner(), &scope, &actor, Rights::WRITE)
            .await?;
        println!("{}", serde_json::json!({"initialized":true,"scope":scope}));
        return Ok(());
    }
    if matches!(options.operation.as_str(), "export" | "restore") {
        use std::io::Write;
        let path = options
            .snapshot
            .ok_or(Error::Invalid("provide --snapshot"))?;
        if options.operation == "export" {
            let bytes = engine.export_scope(&engine.owner(), &scope).await?;
            let mut flags = std::fs::File::options();
            flags.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                flags.mode(0o600);
            }
            let mut file = flags.open(path)?;
            file.write_all(&bytes)?;
            file.sync_all()?;
        } else {
            let dest = options
                .destination
                .ok_or(Error::Invalid("provide --destination"))?;
            engine
                .restore_scope(&engine.owner(), &scope, &std::fs::read(path)?, &dest)
                .await?;
        }
        println!(
            "{}",
            serde_json::json!({"operation":options.operation,"scope":scope})
        );
        return Ok(());
    }
    let model = options
        .embeddings
        .map(|file| hexmem::WordVectors::load(&std::fs::read(file)?))
        .transpose()?;
    if matches!(options.operation.as_str(), "stage" | "activate" | "index") {
        use hexmem::Embedding;
        let m = model
            .as_ref()
            .ok_or(Error::Invalid("provide --embeddings"))?;
        let owner = engine.owner();
        let output = match options.operation.as_str() {
            "stage" => {
                serde_json::json!({"active":false,"staging":engine.stage_index(&owner,&scope,m,128).await?})
            }
            "activate" => {
                serde_json::json!({"active":true,"generation":engine.activate_index(&owner,&scope,&m.space()).await?})
            }
            _ => serde_json::json!(engine.index_pending(&owner, &scope, m, 128).await?),
        };
        println!("{output}");
        return Ok(());
    }
    let session = Session {
        engine,
        actor,
        scope,
        model,
    };
    if options.operation == "serve" {
        return crate::http::serve(session, &options.root, options.port).await;
    }
    if options.operation == "mcp" {
        return session
            .serve_with_indexer(session.engine.with_task(mcp::serve(&session)))
            .await;
    }
    let mut bytes = Vec::new();
    io::stdin()
        .lock()
        .take(mcp::MAX_FRAME + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > mcp::MAX_FRAME {
        return Err(Error::Invalid("request too large"));
    }
    let args =
        serde_json::from_slice(&bytes).map_err(|_| Error::Invalid("expected JSON on stdin"))?;
    match options.operation.as_str() {
        "observe" => {
            let event: hexmem::SourceEvent = serde_json::from_value(args)
                .map_err(|_| Error::Invalid("expected key, origin and text"))?;
            let command = hexmem::Command {
                scope: session.scope.clone(),
                key: event.key,
                origin: event.origin,
                statement: event.text.clone(),
                source: event.text,
                rationale: None,
                aliases: vec![],
                effective_from: None,
            };
            let receipt = session
                .engine
                .observe(&session.engine.owner(), command)
                .await?;
            println!("{}", serde_json::json!(receipt));
        }
        "verify" => {
            #[derive(serde::Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Verification {
                subject: hexmem::Ref,
                observation: hexmem::Ref,
            }
            let input: Verification = serde_json::from_value(args)
                .map_err(|_| Error::Invalid("expected subject and observation references"))?;
            if input.subject.address.scope != session.scope
                || input.observation.address.scope != session.scope
            {
                return Err(Error::NotFound);
            }
            session
                .engine
                .link(
                    &session.engine.owner(),
                    &input.subject,
                    hexmem::Relation::VerifiedBy,
                    &input.observation,
                )
                .await?;
            println!("{}", serde_json::json!({"linked":true}));
        }
        "capture-policy" => {
            #[derive(serde::Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Policy {
                enabled: bool,
            }
            let req: Policy = serde_json::from_value(args)
                .map_err(|_| Error::Invalid("expected enabled flag"))?;
            session
                .engine
                .set_capture(
                    &session.engine.owner(),
                    &session.scope,
                    &session.actor,
                    req.enabled,
                )
                .await?;
            println!("{}", serde_json::json!({"enabled":req.enabled}));
        }
        "source-event" => {
            let source =
                serde_json::from_value(args).map_err(|_| Error::Invalid("expected event"))?;
            println!(
                "{}",
                serde_json::json!(
                    session
                        .engine
                        .source_event(&session.actor, &session.scope, &source)
                        .await?
                )
            );
        }
        "project-open" | "task-start" => println!("{}", session.call("contextualize", args).await?),
        "retry-learning" => {
            #[derive(serde::Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Retry {
                event: String,
                confirmed_not_sent: bool,
            }
            let req: Retry = serde_json::from_value(args)
                .map_err(|_| Error::Invalid("expected event and confirmation"))?;
            session
                .engine
                .retry_learning(
                    &session.engine.owner(),
                    &session.scope,
                    &req.event,
                    req.confirmed_not_sent,
                )
                .await?;
            let source = session
                .engine
                .review(&session.actor, &session.scope, &req.event)
                .await?;
            println!(
                "{}",
                serde_json::json!(
                    session
                        .engine
                        .learn_local(&session.actor, &session.scope, source)
                        .await?
                )
            );
        }
        "purge" => println!(
            "{}",
            serde_json::json!({"removed":session.engine.purge(&session.engine.owner(),&session.scope,128).await?})
        ),
        "jobs" => println!(
            "{}",
            serde_json::json!(session.engine.jobs(&session.actor, &session.scope).await?)
        ),
        "resolve-job" => {
            #[derive(serde::Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Resolve {
                reference: hexmem::Ref,
                action: hexmem::Resolution,
            }
            let task: Resolve = serde_json::from_value(args)
                .map_err(|_| Error::Invalid("expected reference and action"))?;
            if task.reference.address.scope != session.scope {
                return Err(Error::NotFound);
            }
            session
                .engine
                .resolve_job(&session.engine.owner(), &task.reference, task.action)
                .await?;
            println!("{}", serde_json::json!({"resolved":true}));
        }
        _ => println!("{}", session.call(&options.operation, args).await?),
    }
    Ok(())
}
