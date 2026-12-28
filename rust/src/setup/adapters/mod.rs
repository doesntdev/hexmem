//! Native configuration boundaries. Entries are never evaluated or launched here.
use super::{
    host::{Client, Host, Mode, State, Target},
    transaction::{Change, digest, read_text},
};
use crate::managed;
mod claude;
mod codex;
mod hermes;
mod opencode;
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

/// Only installer-supplied text and structural punctuation go into a receipt.
/// No unrelated settings, process environment, transcripts or API keys.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Insert {
    text: String,
    restore: String,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(super) struct Owned {
    pub path: PathBuf,
    created: bool,
    hash: String,
    inserts: Vec<Insert>,
}
impl Owned {
    fn remove(&self, before: Option<&str>, repair: bool) -> Result<Option<String>> {
        let Some(text) = before else {
            ensure!(
                self.created || repair,
                "missing configuration: {}",
                self.path.display()
            );
            return Ok(None);
        };
        if self.created && digest(text) == self.hash {
            return Ok(None);
        }
        ensure!(
            !self.inserts.is_empty(),
            "modified managed file, refusing to overwrite: {}",
            self.path.display()
        );
        let mut out = text.to_owned();
        for edit in self.inserts.iter().rev() {
            ensure!(
                !edit.text.is_empty() && edit.restore.chars().all(structural),
                "invalid managed edit"
            );
            let n = out.matches(&edit.text).count();
            ensure!(
                n == 1,
                "managed section changed or duplicated: {}",
                self.path.display()
            );
            out = out.replacen(&edit.text, &edit.restore, 1);
        }
        // A caller may append keys inside our table or object. Removing a
        // byte-identical fragment must not reparent them or break the syntax.
        if digest(text) != self.hash {
            match self.path.file_name().and_then(|f| f.to_str()) {
                Some("config.toml") => codex::check_inverse(text, &out)?,
                Some("config.yaml") => hermes::check_inverse(text, &out)?,
                Some("opencode.json" | "opencode.jsonc" | "config.json") => {
                    opencode::check_inverse(
                        text,
                        &out,
                        self.inserts
                            .iter()
                            .any(|i| i.text.contains("\"hexmem_remember\"")),
                    )?
                }
                _ => {}
            }
        }
        Ok(Some(out))
    }
}

/// Drop a now-empty container only if it did not exist in the prior document.
fn remove_section(
    doc: &mut serde_json::Value,
    clean: &serde_json::Value,
    section: &str,
) -> Result<()> {
    let map = doc
        .get_mut(section)
        .and_then(serde_json::Value::as_object_mut)
        .context("managed server table changed")?;
    ensure!(map.remove("hexmem").is_some(), "managed server moved");
    if map.is_empty() && clean.get(section).is_none() {
        doc.as_object_mut().context("invalid root")?.remove(section);
    }
    Ok(())
}
fn structural(c: char) -> bool {
    c.is_whitespace() || "[]{}:,".contains(c)
}

/// A reversible edit to a shared document. Callers parse before and after the edit.
pub(super) struct Document {
    pub text: String,
    inserts: Vec<Insert>,
}
impl Document {
    fn splice(&mut self, start: usize, end: usize, insert: &str) -> Result<()> {
        let old = self.text.get(start..end).context("invalid config span")?;
        ensure!(
            old.chars().all(structural) && !insert.is_empty(),
            "only structural characters may be replaced"
        );
        let restore = old.to_owned();
        self.text.replace_range(start..end, insert);
        ensure!(
            self.text.matches(insert).count() == 1,
            "ambiguous managed section"
        );
        self.inserts.push(Insert {
            text: insert.into(),
            restore,
        });
        Ok(())
    }
    fn append(&mut self, text: &str) -> Result<()> {
        let prefix = if self.text.is_empty() || self.text.ends_with('\n') {
            ""
        } else {
            "\n"
        };
        let s = format!("{prefix}{text}");
        let pos = self.text.len();
        self.splice(pos, pos, &s)
    }
}

pub(super) struct Edits {
    changes: BTreeMap<PathBuf, Change>,
    owned: Vec<Owned>,
}
impl Edits {
    pub fn open(old: &[Owned], repair: bool) -> Result<Self> {
        let mut changes = BTreeMap::new();
        for item in old {
            let current = read_text(&item.path)?;
            let clean = item.remove(current.as_deref(), repair)?;
            ensure!(
                changes
                    .insert(item.path.clone(), Change::new(&item.path, current, clean))
                    .is_none(),
                "duplicate receipt path"
            );
        }
        Ok(Self {
            changes,
            owned: Vec::new(),
        })
    }
    fn get(&mut self, path: &Path) -> Result<&mut Change> {
        use std::collections::btree_map::Entry;
        ensure!(
            !self.owned.iter().any(|f| f.path == path),
            "duplicate output: {}",
            path.display()
        );
        Ok(match self.changes.entry(path.to_owned()) {
            Entry::Occupied(x) => x.into_mut(),
            Entry::Vacant(x) => {
                let before = read_text(path)?;
                x.insert(Change::new(path, before.clone(), before))
            }
        })
    }
    fn skills(&mut self, dir: &Path, mode: Mode) -> Result<()> {
        for &(file, data) in super::kit::files() {
            let Some(relative) = file.strip_prefix(".agents/skills/") else {
                continue;
            };
            if mode == Mode::ReadOnly && relative.starts_with("hexmem-remember/") {
                continue;
            }
            self.exclusive(&dir.join(relative), std::str::from_utf8(data)?.into())?;
        }
        Ok(())
    }
    fn exclusive(&mut self, path: &Path, text: String) -> Result<()> {
        let change = self.get(path)?;
        ensure!(
            change.after.is_none(),
            "file already exists outside HexMem: {}",
            path.display()
        );
        let hash = digest(&text);
        change.after = Some(text);
        self.owned.push(Owned {
            path: path.into(),
            created: true,
            hash,
            inserts: vec![],
        });
        Ok(())
    }
    fn document(
        &mut self,
        path: &Path,
        initial: &str,
        edit: impl FnOnce(&mut Document) -> Result<()>,
    ) -> Result<()> {
        let change = self.get(path)?;
        let created = change.after.is_none();
        let mut doc = Document {
            text: change.after.clone().unwrap_or_else(|| initial.into()),
            inserts: vec![],
        };
        edit(&mut doc)?;
        ensure!(!doc.inserts.is_empty(), "no managed section was produced");
        let owned = Owned {
            path: path.into(),
            created,
            hash: digest(&doc.text),
            inserts: doc.inserts,
        };
        ensure!(
            owned.remove(Some(&doc.text), false)? == change.after,
            "configuration cannot be reversed safely"
        );
        change.after = Some(doc.text);
        self.owned.push(owned);
        Ok(())
    }
    pub fn finish(self) -> (Vec<Change>, Vec<Owned>) {
        (self.changes.into_values().collect(), self.owned)
    }
}

pub(super) struct Install<'a> {
    pub target: &'a Target,
    pub host: &'a Host,
    pub runtime: &'a Path,
    pub mode: Mode,
    pub id: String,
}
impl Install<'_> {
    fn args(&self) -> [&str; 3] {
        ["connect", "--binding", &self.id]
    }
    fn export(&self) -> serde_json::Value {
        serde_json::json!({"mcpServers":{"hexmem":{"command":self.runtime,"args":self.args()}}})
    }
    pub fn store(&self) -> PathBuf {
        managed::root(self.host, &self.id)
    }
}

pub(super) trait Adapter {
    fn detect(&self, host: &Host) -> Result<Vec<Target>>;
    fn existing(&self, target: &Target) -> Result<bool>;
    fn plan(&self, spec: &Install<'_>, edits: &mut Edits) -> Result<String>;
    /// Report higher-priority overrides separately from an installed file.
    fn approved(&self, _target: &Target) -> Result<bool> {
        Ok(true)
    }
    fn probe(&self, _target: &Target) -> Result<()> {
        Ok(())
    }
}
struct Manual;
impl Adapter for Manual {
    fn detect(&self, host: &Host) -> Result<Vec<Target>> {
        Ok(vec![Target::new(Client::Manual, host.data.clone())])
    }
    fn existing(&self, t: &Target) -> Result<bool> {
        Ok(t.home
            .join("manual")
            .join(t.id())
            .join("mcp.json")
            .try_exists()?)
    }
    fn plan(&self, spec: &Install<'_>, edits: &mut Edits) -> Result<String> {
        ensure!(
            spec.mode == Mode::ReadOnly,
            "manual clients have read-only access"
        );
        let dir = spec.host.data.join("manual").join(&spec.id);
        let path = dir.join("mcp.json");
        edits.exclusive(&path, serde_json::to_string_pretty(&spec.export())?)?;
        edits.exclusive(&dir.join("instructions.md"), super::kit::policy(spec.mode))?;
        Ok(format!(
            "Manual · add the command and arguments from {} to your app. Not connected yet.",
            path.display()
        ))
    }
}
pub(super) fn adapter(client: Client) -> Result<&'static dyn Adapter> {
    match client {
        Client::Hermes => Ok(&hermes::Hermes),
        Client::Codex => Ok(&codex::Codex),
        Client::OpenCode => Ok(&opencode::OpenCode),
        Client::Claude => Ok(&claude::ClaudeCode),
        Client::Manual => Ok(&Manual),
        _ => bail!("no adapter for this client"),
    }
}
pub(super) fn detect(host: &Host) -> Result<Vec<Target>> {
    let mut rows = vec![];
    for id in [
        Client::Hermes,
        Client::Codex,
        Client::OpenCode,
        Client::Claude,
        Client::Manual,
    ] {
        let adapter = adapter(id)?;
        for mut t in adapter.detect(host)? {
            t.state = match adapter.existing(&t) {
                Ok(true) => State::Existing,
                Ok(false) => t.state,
                Err(_) => State::Conflict,
            };
            rows.push(t)
        }
    }
    Ok(rows)
}
