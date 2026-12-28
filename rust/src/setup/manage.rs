//! Turn a user selection into a list of exact, reviewable edits before writing.
use super::{
    host::{Client, Host, Mode},
    runtime::Runtime,
    transaction::{self, Change, Lock, read_text},
    wizard::{Choice, Operation},
};
use crate::managed::{self, Binding};
use anyhow::{Result, ensure};
use serde_json::json;

pub(super) struct Plan {
    pub title: String,
    pub detail: String,
    pub changes: Vec<Change>,
    pub binding: Option<Binding>,
    pub next: String,
}
impl Plan {
    pub fn describe(&self, view: &mut String) {
        view.push_str(&format!("\n  {}  ·  {}\n", self.title, self.detail));
        for edit in self.changes.iter().filter(|c| c.changed()) {
            let action = match (&edit.before, &edit.after) {
                (None, _) => "+",
                (_, None) => "−",
                _ => "~",
            };
            view.push_str(&format!("    {action} {}\n", edit.path.display()));
        }
    }
    pub async fn apply(&self, lock: &Lock, host: &Host) -> Result<()> {
        if let Some(b) = &self.binding {
            managed::provision(host, b).await?;
        }
        transaction::apply(lock, &self.changes)
    }
}

pub(super) fn plan(choice: &Choice, runtime: &Runtime, host: &Host) -> Result<Plan> {
    let t = &choice.target;
    let mut plan = Plan {
        title: t.label(),
        detail: "install executable".into(),
        changes: vec![],
        binding: None,
        next: "CLI installed".into(),
    };
    if t.client == Client::Cli {
        return Ok(plan);
    }
    ensure!(
        t.client == Client::Manual
            && matches!(choice.operation, Operation::Install(Mode::ReadOnly)),
        "unsupported selection"
    );
    let id = t.id();
    let b = Binding::new(id.clone(), Mode::ReadOnly);
    let export = host.data.join("manual").join(&id).join("mcp.json");
    let entry =
        json!({"mcpServers":{"hexmem":{"command":runtime.path,"args":["connect","--binding",id]}}});
    for (path, text) in [
        (managed::file(host, &id), serde_json::to_string(&b)?),
        (export.clone(), serde_json::to_string_pretty(&entry)?),
    ] {
        let before = read_text(&path)?;
        ensure!(
            before.as_ref().is_none_or(|s| *s == text),
            "existing file differs: {}",
            path.display()
        );
        plan.changes.push(Change::new(&path, before, Some(text)));
    }
    plan.detail = format!(
        "manual · read only · {}",
        managed::root(host, &id).display()
    );
    plan.binding = Some(b);
    plan.next = format!(
        "Manual · add the command and arguments from {} to your app. Not connected yet.",
        export.display()
    );
    Ok(plan)
}
