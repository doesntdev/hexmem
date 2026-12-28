//! Edit the effective Hermes profile, never the whole checkout. Validate the
//! semantic delta against a full YAML parse, while preserving unrelated bytes.
use super::{Adapter, Client, Document, Edits, Host, Install, Mode, Target, read_text};
use crate::setup::{host::location, kit};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{fs, path::Path};

pub(super) struct Hermes;
const POLICY: &str = "hexmem-policy";
fn parse(text: &str) -> Result<Value> {
    if text
        .lines()
        .all(|l| l.trim().is_empty() || l.trim_start().starts_with('#'))
    {
        return Ok(json!({}));
    }
    let data: Value = serde_saphyr::from_str(text).map_err(|_| {
        anyhow::anyhow!(
            "unsupported or ambiguous Hermes YAML; keep the original and use manual setup"
        )
    })?;
    ensure!(data.is_object(), "expected a YAML mapping");
    Ok(data)
}
fn entry(text: &str, name: &str, indent: usize) -> Result<(usize, usize)> {
    let mut start = 0;
    for line in text.split_inclusive('\n') {
        let stripped = line.trim_start_matches(' ');
        if line.len() - stripped.len() == indent
            && let Some(rest) = stripped
                .strip_prefix(name)
                .and_then(|s| s.strip_prefix(':'))
        {
            return Ok((
                start + line.len() - rest.trim_start_matches(' ').len(),
                start + line.len(),
            ));
        }
        start += line.len();
    }
    anyhow::bail!("cannot safely locate the {name} block; choose manual setup")
}
fn child_indent(text: &str, end: usize, default: usize) -> usize {
    text[end..]
        .lines()
        .find(|line| !line.trim().is_empty() && !line.trim_start().starts_with('#'))
        .map(|s| s.len() - s.trim_start_matches(' ').len())
        .filter(|&n| n > 0)
        .unwrap_or(default)
}
fn add_child(
    doc: &mut Document,
    original: &Value,
    section: &str,
    key: &str,
    value: &Value,
) -> Result<()> {
    let Some(existing) = original.get(section) else {
        return doc.append(&format!("{section}:\n  {key}: {value}\n"));
    };
    ensure!(
        existing.is_object() && existing.get(key).is_none(),
        "{section}.{key} is already configured or not a mapping"
    );
    let (value_at, end) = entry(&doc.text, section, 0)?;
    let rest = doc.text[value_at..end].trim();
    if rest.starts_with('{') {
        let comma = if existing.as_object().is_some_and(|m| m.is_empty()) {
            ""
        } else {
            ", "
        };
        return doc.splice(
            value_at + 1,
            value_at + 1,
            &format!("\"{key}\": {value}{comma}"),
        );
    }
    ensure!(
        rest.is_empty() || rest.starts_with('#'),
        "unsupported inline {section} section"
    );
    let spaces = " ".repeat(child_indent(&doc.text, end, 2));
    doc.splice(end, end, &format!("{spaces}{key}: {value}\n"))
}
fn enable_policy(doc: &mut Document, old: &Value) -> Result<()> {
    let Some(list) = old.pointer("/skills/auto_load") else {
        return add_child(doc, old, "skills", "auto_load", &json!([POLICY]));
    };
    let items = list.as_array().context("skills.auto_load must be a list")?;
    ensure!(
        !items.iter().any(|item| item == POLICY),
        "a HexMem policy is already configured"
    );
    let (_, from) = entry(&doc.text, "skills", 0)?;
    let indent = child_indent(&doc.text, from, 2);
    let (index, end) = entry(&doc.text[from..], "auto_load", indent)?;
    let index = index + from;
    let end = end + from;
    let rest = doc.text[index..end].trim();
    if rest.starts_with('[') {
        let comma = if items.is_empty() { "" } else { ", " };
        doc.splice(index + 1, index + 1, &format!("\"{POLICY}\"{comma}"))
    } else {
        ensure!(
            rest.is_empty() || rest.starts_with('#'),
            "unsupported skills.auto_load syntax"
        );
        let spaces = " ".repeat(child_indent(&doc.text, end, indent + 2));
        doc.splice(end, end, &format!("{spaces}- {POLICY}\n"))
    }
}
fn configure(doc: &mut Document, spec: &Install<'_>) -> Result<()> {
    let mut expected = parse(&doc.text)?;
    let mut tools = vec![
        "contextualize",
        "inspect",
        "search",
        "resolve",
        "recall",
        "context",
        "expand",
        "explain",
        "index_status",
    ];
    if spec.mode != Mode::ReadOnly {
        tools.extend(["remember", "revise"]);
    }
    let server = json!({"command":spec.runtime,"args":spec.args(),"enabled":true,
        "trust":if spec.mode==Mode::Confirmed{"full"}else{"untrusted"},
        "tools":{"include":tools,"resources":false,"prompts":false},
        "sampling":{"enabled":false},"elicitation":{"enabled":false},"supports_parallel_tool_calls":false});
    add_child(doc, &expected, "mcp_servers", "hexmem", &server)?;
    enable_policy(doc, &expected)?;
    let mut list = expected
        .pointer("/skills/auto_load")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    list.insert(0, json!(POLICY));
    expected["skills"]["auto_load"] = Value::Array(list);
    expected["mcp_servers"]["hexmem"] = server;
    ensure!(
        parse(&doc.text)? == expected,
        "could not preserve the rest of the Hermes configuration"
    );
    Ok(())
}
impl Adapter for Hermes {
    fn detect(&self, host: &Host) -> Result<Vec<Target>> {
        let base = location("HERMES_HOME", host.home.join(".hermes"))?;
        let mut first = Target::new(Client::Hermes, base.clone());
        first.profile = if base
            .parent()
            .and_then(Path::file_name)
            .is_some_and(|p| p == "profiles")
        {
            base.file_name()
                .and_then(|p| p.to_str())
                .context("invalid profile name")?
                .to_string()
        } else {
            "default".into()
        };
        let mut rows = vec![first];
        let profiles = base.join("profiles");
        if profiles.symlink_metadata().is_ok_and(|m| m.is_dir()) {
            for entry in fs::read_dir(profiles)? {
                let entry = entry?;
                if !entry.file_type()?.is_dir() {
                    continue;
                }
                let Some(name) = entry.file_name().to_str().map(str::to_string) else {
                    continue;
                };
                if name.starts_with('.')
                    || name.chars().any(char::is_control)
                    || !entry.path().join("config.yaml").is_file()
                {
                    continue;
                }
                let mut row = Target::new(Client::Hermes, entry.path());
                row.profile = name;
                rows.push(row);
            }
        }
        Ok(rows)
    }
    fn existing(&self, t: &Target) -> Result<bool> {
        let parsed = parse(&read_text(&t.home.join("config.yaml"))?.unwrap_or_default())?;
        Ok(parsed.pointer("/mcp_servers/hexmem").is_some()
            || parsed
                .pointer("/skills/auto_load")
                .and_then(Value::as_array)
                .is_some_and(|v| v.iter().any(|k| k == POLICY)))
    }
    fn plan(&self, spec: &Install<'_>, edits: &mut Edits) -> Result<String> {
        let dir = spec.target.home.join("skills/hexmem");
        for name in ["hexmem-recall", "hexmem-remember", POLICY] {
            ensure!(
                !spec
                    .target
                    .home
                    .join("skills")
                    .join(name)
                    .join("SKILL.md")
                    .try_exists()?,
                "conflicting profile skill: {name}"
            );
        }
        edits.skills(&dir, spec.mode)?;
        edits.exclusive(&dir.join("hexmem-policy/SKILL.md"),format!("---\nname: {POLICY}\ndescription: Use when prior work or confirmed decisions affect a task.\n---\n\n{}",kit::policy(spec.mode)))?;
        edits.document(&spec.target.home.join("config.yaml"), "", |doc| {
            configure(doc, spec)
        })?;
        Ok("Configured in this profile. Start a new Hermes chat and confirm the policy and tools are loaded.".into())
    }
    fn probe(&self, _: &Target) -> Result<()> {
        for parent in std::env::current_dir()?.ancestors() {
            for dir in [".agents/skills", ".hermes/skills"] {
                for name in ["hexmem-recall", "hexmem-remember", POLICY] {
                    ensure!(
                        !parent.join(dir).join(name).join("SKILL.md").try_exists()?,
                        "project skills may override the selected profile; review them first"
                    );
                }
            }
            if parent.join(".git").exists() {
                break;
            }
        }
        Ok(())
    }
}

pub(super) fn check_inverse(current: &str, clean: &str) -> Result<()> {
    let mut expected = parse(current)?;
    let after = parse(clean)?;
    super::remove_section(&mut expected, &after, "mcp_servers")?;
    let names = expected
        .pointer_mut("/skills/auto_load")
        .and_then(Value::as_array_mut)
        .context("changed Hermes skill settings")?;
    let position = names
        .iter()
        .position(|v| v == POLICY)
        .context("policy moved")?;
    names.remove(position);
    if names.is_empty() && after.pointer("/skills/auto_load").is_none() {
        let skills = expected["skills"]
            .as_object_mut()
            .context("changed skills section")?;
        skills.remove("auto_load");
        if skills.is_empty() && after.get("skills").is_none() {
            expected
                .as_object_mut()
                .context("invalid root")?
                .remove("skills");
        }
    }
    ensure!(
        expected == after,
        "removing HexMem would affect unrelated Hermes settings"
    );
    Ok(())
}
