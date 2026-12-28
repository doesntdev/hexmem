//! Local ownership receipts. No chat content, config snapshots, environment or credentials.
use super::{
    adapters::{self, Edits, Install, Owned},
    host::{Client, Host, Mode, State, Target, absolute},
    runtime::file_hash,
    transaction::{self, read_text},
};
use crate::managed::{self, Binding};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{fs, path::PathBuf};

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Receipt {
    pub client: Client,
    pub profile: String,
    pub home: PathBuf,
    pub runtime: PathBuf,
    pub version: String,
    pub digest: String,
    pub binding: Binding,
    pub active: bool,
    pub files: Vec<Owned>,
}
pub(super) fn path(host: &Host, id: &str) -> PathBuf {
    host.data.join("receipts").join(format!("{id}.json"))
}
impl Receipt {
    pub fn parse(text: &str, host: &Host, id: &str) -> Result<Self> {
        let r: Self = serde_json::from_str(text).context("invalid installer receipt")?;
        ensure!(
            managed::valid_id(id)
                && r.binding.id == id
                && r.target().id() == id
                && r.client != Client::Cli,
            "receipt identity mismatch"
        );
        ensure!(
            absolute(&r.home)
                && !r.profile.chars().any(char::is_control)
                && r.runtime.starts_with(host.data.join("versions"))
                && absolute(&r.runtime),
            "invalid registration paths"
        );
        ensure!(
            r.files.iter().all(|f| absolute(&f.path)
                && (f.path.starts_with(&r.home)
                    || f.path.starts_with(host.data.join("bundles").join(id))
                    || f.path.starts_with(host.data.join("manual").join(id)))),
            "unrelated receipt path"
        );
        Ok(r)
    }
    pub fn target(&self) -> Target {
        Target {
            client: self.client,
            home: self.home.clone(),
            profile: self.profile.clone(),
            state: State::Managed,
        }
    }
    pub fn spec<'a>(&'a self, t: &'a Target, host: &'a Host) -> Install<'a> {
        Install {
            target: t,
            host,
            runtime: &self.runtime,
            mode: self.binding.mode,
            id: self.binding.id.clone(),
        }
    }
    pub fn verify(&self, host: &Host, t: &Target) -> Result<()> {
        ensure!(
            self.active && Binding::load(host, &t.id())? == self.binding,
            "inactive or mismatched binding"
        );
        ensure!(
            transaction::regular(&self.runtime)? && file_hash(&self.runtime)? == self.digest,
            "missing or changed runtime"
        );
        self.verify_policy(host, t)
    }
    fn verify_policy(&self, host: &Host, t: &Target) -> Result<()> {
        let adapter = adapters::adapter(self.client)?;
        let mut check = Edits::open(&self.files, false)?;
        adapter.plan(&self.spec(t, host), &mut check)?;
        let (edits, _) = check.finish();
        ensure!(
            edits.iter().all(|c| !c.changed()),
            "registration or agent guidance needs attention"
        );
        adapter.probe(t)?;
        Ok(())
    }
    pub fn enumerated(&self, host: &Host) -> Result<bool> {
        let proof = read_text(&managed::seen(host, &self.binding.id))?;
        Ok(proof == Some(self.binding.fingerprint()?))
    }
}

pub(super) fn list(host: &Host) -> Result<Vec<Target>> {
    let mut rows = adapters::detect(host)?;
    let dir = host.data.join("receipts");
    if dir.try_exists()? {
        transaction::check_dir(&host.data, true)?;
        transaction::check_dir(&dir, true)?;
        for item in fs::read_dir(&dir)? {
            let entry = item?;
            let p = entry.path();
            if p.extension().is_none_or(|s| s != "json") {
                continue;
            }
            let id = p
                .file_stem()
                .and_then(|s| s.to_str())
                .context("invalid receipt name")?;
            let text = read_text(&p)?.context("receipt disappeared")?;
            let r = Receipt::parse(&text, host, id)?;
            if r.active {
                match rows.iter_mut().find(|t| t.id() == id) {
                    Some(row) => row.state = State::Managed,
                    None => rows.push(r.target()),
                }
            }
        }
    }
    rows.sort_by_key(|t| {
        (
            match t.state {
                State::Detected => 0,
                State::Managed | State::Existing | State::Conflict => 1,
                State::Available => 2,
                State::Missing => 3,
            },
            t.label(),
        )
    });
    rows.push(Target::new(Client::Cli, host.data.clone()));
    Ok(rows)
}

#[derive(Serialize)]
pub(super) struct Report {
    pub id: String,
    pub name: String,
    pub state: &'static str,
    pub mode: Option<Mode>,
    pub tools_seen: bool,
    pub online: Option<bool>,
    pub writes_enabled: bool,
    pub next: String,
    pub ok: bool,
}

pub(super) async fn diagnose(host: &Host, target: &Target) -> Report {
    let mut report = Report {
        id: target.id(),
        name: target.label(),
        state: "unmanaged",
        mode: None,
        tools_seen: false,
        online: None,
        writes_enabled: false,
        next: "Check this connection in the client. HexMem does not own it.".into(),
        ok: true,
    };
    if target.state == State::Existing {
        return report;
    }
    let result: Result<()> = async {
        let text =
            read_text(&path(host, &target.id()))?.context("no matching installer receipt")?;
        let r = Receipt::parse(&text, host, &target.id())?;
        r.verify(host, target)?;
        if !adapters::adapter(target.client)?.approved(target)? {
            report.state = "approval required";
            report.next =
                "Enable the local HexMem plugin in your client and check its tool list.".into();
            return Ok(());
        }
        let live = managed::online(host, &r.binding).await?;
        report.online = Some(live);
        report.tools_seen = r.enumerated(host)?;
        report.writes_enabled = r.binding.enabled;
        report.mode = Some(r.binding.mode);
        report.state = if r.binding.mode != Mode::ReadOnly && !r.binding.enabled {
            "approval required"
        } else if live {
            "connected"
        } else if report.tools_seen {
            "tools discovered"
        } else {
            "configured"
        };
        report.next = if !report.tools_seen {
            "Start the client and load its HexMem tools."
        } else if r.binding.mode != Mode::ReadOnly && !r.binding.enabled {
            "Verify the guidance and client permissions, close that client and select Finish setup."
        } else {
            "Verify recall in a fresh chat. Agent behavior is not inferred from tool discovery."
        }
        .into();
        Ok(())
    }
    .await;
    if result.is_err() {
        report.state = "needs attention";
        report.next="Review the active registration, policy and managed files. Use setup to repair missing files.".into();
        report.ok = false;
    }
    report
}

/// A changed or missing policy must never silently turn prompted writes into
/// automatic ones. User-owned settings are read in memory and never logged.
pub(super) fn writer_ready(host: &Host, binding: &Binding) -> Result<()> {
    let text = read_text(&path(host, &binding.id))?.context("missing receipt")?;
    let receipt = Receipt::parse(&text, host, &binding.id)?;
    ensure!(
        receipt.active
            && &receipt.binding == binding
            && binding.enabled
            && binding.mode != Mode::ReadOnly,
        "inactive writer"
    );
    let target = receipt.target();
    ensure!(
        adapters::adapter(target.client)?.approved(&target)?,
        "client permission unavailable"
    );
    receipt.verify_policy(host, &target)
}
