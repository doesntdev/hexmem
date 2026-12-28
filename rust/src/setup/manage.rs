//! Plan using current data, then validate exactly that plan under a single writer lock.
use super::{
    adapters::{self, Edits, Install},
    host::{Client, Host, Mode, State},
    receipt::{self, Receipt},
    runtime::Runtime,
    transaction::{self, Change, Lock, read_text},
    wizard::{Choice, Operation},
};
use crate::managed::{self, Binding};
use anyhow::{Context, Result, ensure};
use hexmem::{Config, Engine, Rights};

pub(super) struct Plan {
    pub title: String,
    detail: String,
    changes: Vec<Change>,
    binding: Option<Binding>,
    activation: Option<i64>,
    pub next: String,
    pub stage: bool,
    pub ok: bool,
}
impl Plan {
    pub fn describe(&self, view: &mut String, details: &mut String) {
        view.push_str(&format!("\n  {}  ·  {}\n", self.title, self.detail));
        for edit in self.changes.iter().filter(|c| c.changed()) {
            let action = match (&edit.before, &edit.after) {
                (None, _) => "+",
                (_, None) => "−",
                _ => "~",
            };
            details.push_str(&format!("    {action} {}\n", edit.path.display()));
        }
    }
    pub fn needs_lock(&self) -> bool {
        self.stage || self.changes.iter().any(Change::changed)
    }
    pub async fn apply(&self, lock: &Lock, host: &Host) -> Result<()> {
        transaction::validate(&self.changes)?;
        if let Some(b) = &self.binding {
            if let Some(expected) = self.activation {
                let db = Engine::open(Config::new(managed::root(host, &b.id)))
                    .await
                    .context("close this client's active sessions, then finish setup")?;
                let granted = db
                    .set_grant_if_current(
                        &db.owner(),
                        &b.id,
                        &db.principal("agent")?,
                        expected,
                        Rights::WRITE,
                    )
                    .await?;
                ensure!(
                    granted == b.generation,
                    "the grant changed; do not activate this binding"
                );
            } else {
                managed::provision(host, b).await?;
            }
        }
        transaction::apply(lock, &self.changes)
    }
}

pub(super) async fn plan(choice: &Choice, runtime: &Runtime, host: &Host) -> Result<Plan> {
    let t = &choice.target;
    let op = choice.operation;
    let mut plan = Plan {
        title: t.label(),
        detail: "keep unchanged".into(),
        changes: vec![],
        binding: None,
        activation: None,
        next: "Unchanged".into(),
        stage: false,
        ok: true,
    };
    if op == Operation::Keep {
        return Ok(plan);
    }
    if op == Operation::Check {
        let report = receipt::diagnose(host, t).await;
        plan.detail = report.state.into();
        plan.next = report.next;
        plan.ok = report.ok;
        return Ok(plan);
    }
    if t.client == Client::Cli {
        plan.stage = true;
        plan.detail = "install executable only".into();
        plan.next = "CLI installed".into();
        return Ok(plan);
    }
    let id = t.id();
    let receipt_path = receipt::path(host, &id);
    let binding_path = managed::file(host, &id);
    let original = read_text(&receipt_path)?;
    let prior = original
        .as_ref()
        .map(|s| Receipt::parse(s, host, &id))
        .transpose()?;
    let current = prior.as_ref().filter(|r| r.active);
    let before = read_text(&binding_path)?;
    if let Some(r) = current {
        ensure!(
            t.state == State::Managed,
            "already managed; rerun setup and choose the existing entry"
        );
        ensure!(
            before
                .as_deref()
                .map(serde_json::from_str::<Binding>)
                .transpose()?
                .as_ref()
                == Some(&r.binding)
                || (before.is_none() && matches!(op, Operation::Disconnect | Operation::Repair)),
            "changed binding; no permission to overwrite"
        );
    } else {
        ensure!(
            before.is_none() && matches!(op, Operation::Install(_)),
            "no matching owned registration"
        );
    }
    let store = managed::root(host, &id);
    if prior.is_some() && op != Operation::Disconnect {
        ensure!(
            transaction::regular(&store.join("hexmem.db"))?,
            "existing memory missing; setup will not reset this directory"
        )
    }
    let source = current.map(|r| r.files.as_slice()).unwrap_or_default();
    let mut edits = Edits::open(source, op == Operation::Repair)?;
    let mut binding = current
        .map(|r| r.binding.clone())
        .unwrap_or_else(|| Binding::new(id.clone(), Mode::ReadOnly));
    if let Some(previous) = &prior {
        binding.generation = previous.binding.generation;
    }
    let adapter = adapters::adapter(t.client)?;
    if op == Operation::Disconnect {
        plan.detail = format!("disconnect only · keep {}", store.display());
        plan.next = "Disconnected. Memory and installed executable retained.".into();
        if t.client == Client::Manual {
            plan.next
                .push_str(" Remove the imported entry in your app too.");
        }
        if t.client == Client::Claude {
            plan.next.push_str(" Remove the registration in Claude Code: claude plugin marketplace remove hexmem-local");
        }
        binding.enabled = false;
    } else {
        adapter.probe(t)?;
        if let Operation::Install(mode) = op {
            ensure!(t.modes().contains(&mode), "unsupported permission level");
            if binding.mode != mode || current.is_none() {
                binding.enabled = false;
            }
            binding.mode = mode;
        }
        if op == Operation::Finish {
            let r = current.context("no setup pending")?;
            ensure!(
                !binding.enabled && binding.mode != Mode::ReadOnly,
                "no write approval pending"
            );
            r.verify(host, t)?;
            ensure!(
                adapter.approved(t)?,
                "this client has not enabled the local plugin yet"
            );
            ensure!(
                r.enumerated(host)?,
                "open the client and load its HexMem tools first; verify its policy, close it, then finish setup"
            );
            ensure!(
                runtime.digest == r.digest,
                "use the registered executable to finish setup, or repair it first"
            );
            plan.activation = Some(binding.generation);
            if binding.generation == 1 {
                binding.generation = 2;
            }
            binding.enabled = true;
        }
        let spec = Install {
            target: t,
            host,
            runtime: &runtime.path,
            mode: binding.mode,
            id: id.clone(),
        };
        let tip = adapter.plan(&spec, &mut edits)?;
        plan.detail = format!(
            "{} · {}\n    Scope: this client/profile across projects",
            binding.mode.label(),
            spec.store().display()
        );
        let keys = match t.client {
            Client::Hermes => "mcp_servers.hexmem · skills.auto_load · profile skills",
            Client::Codex => "mcp_servers.hexmem · user instructions · private skills",
            Client::OpenCode => "mcp.hexmem · native permissions · user instructions and skills",
            Client::Claude => "local plugin and marketplace · native approval required",
            Client::Manual => "manual MCP export and instructions",
            Client::Cli => "CLI only",
        };
        plan.detail.push_str(&format!("\n    {keys}"));
        plan.next = tip;
        if plan.activation.is_some() {
            plan.detail.push_str("\n    Apply only if you verified the active guidance and write controls in the client. This enables writes.");
            plan.next = "Writes enabled. Start a new session to refresh the tool catalog.".into();
        } else if !binding.enabled && binding.mode != Mode::ReadOnly {
            plan.detail
                .push_str("\n    Writes stay off until you approve the client and finish setup.");
            plan.next.push_str(" Verify the instructions and permissions, load the tools, close this client, then choose Finish setup.");
        }
        plan.stage = op != Operation::Finish;
        plan.binding = Some(binding.clone());
    }
    let (mut changes, files) = edits.finish();
    let active = op != Operation::Disconnect;
    let next = Receipt {
        client: t.client,
        profile: t.profile.clone(),
        home: t.home.clone(),
        version: env!("CARGO_PKG_VERSION").into(),
        runtime: runtime.path.clone(),
        digest: runtime.digest.clone(),
        binding: binding.clone(),
        files,
        active,
    };
    let after = if active {
        Some(serde_json::to_string(&binding)?)
    } else {
        None
    };
    if before != after || current.is_some_and(|r| r.digest != next.digest) {
        let seen = managed::seen(host, &id);
        if let Some(contents) = read_text(&seen)? {
            changes.push(Change::new(&seen, Some(contents), None));
        }
    }
    changes.push(Change::new(
        &receipt_path,
        original,
        Some(serde_json::to_string(&next)?),
    ));
    // Publish the grant-bearing registration last; when disconnecting revoke it first.
    let binding_edit = Change::new(&binding_path, before, after);
    if active {
        changes.push(binding_edit)
    } else {
        changes.insert(0, binding_edit)
    }
    plan.changes = changes;
    Ok(plan)
}
