//! Keep user configuration and workflows in CODEX_HOME, not a shared .agents tree.
use super::{Adapter, Client, Edits, Host, Install, Mode, Target, read_text};
use crate::setup::{host::location, kit};
use anyhow::{Result, ensure};
use std::path::Path;
use toml_edit::DocumentMut;
pub(super) struct Codex;

fn parse(text: &str) -> Result<DocumentMut> {
    text.parse()
        .map_err(|_| anyhow::anyhow!("cannot safely edit Codex config.toml"))
}
fn has_config(text: &str) -> Result<bool> {
    let doc = parse(text)?;
    Ok(doc
        .get("mcp_servers")
        .and_then(|t| t.get("hexmem"))
        .is_some()
        || doc
            .get("plugins")
            .and_then(|v| v.as_table_like())
            .is_some_and(|plugins| {
                plugins
                    .iter()
                    .any(|(k, _)| k.split('@').next() == Some("hexmem"))
            }))
}
fn check_skills(root: &Path) -> Result<()> {
    for name in ["hexmem-recall", "hexmem-remember"] {
        ensure!(
            !root.join(name).join("SKILL.md").try_exists()?,
            "another source already provides {name}; resolve the conflict in the client first"
        );
    }
    Ok(())
}
impl Adapter for Codex {
    fn detect(&self, host: &Host) -> Result<Vec<Target>> {
        Ok(vec![Target::new(
            Client::Codex,
            location("CODEX_HOME", host.home.join(".codex"))?,
        )])
    }
    fn existing(&self, t: &Target) -> Result<bool> {
        has_config(&read_text(&t.home.join("config.toml"))?.unwrap_or_default())
    }
    fn plan(&self, spec: &Install<'_>, edits: &mut Edits) -> Result<String> {
        let dir = &spec.target.home;
        check_skills(&spec.host.home.join(".agents/skills"))?;
        edits.document(&dir.join("config.toml"),"",|doc|{
            ensure!(!has_config(&doc.text)?,"Codex already has a HexMem registration");
            let program=toml_edit::Value::from(spec.runtime.to_str().ok_or_else(||anyhow::anyhow!("invalid executable path"))?);
            let args=serde_json::to_string(&spec.args())?;
            let mut section=format!("\n[mcp_servers.hexmem]\ncommand = {program}\nargs = {args}\nenabled = true\n");
            if spec.mode==Mode::OnRequest{
                section.push_str("tools.remember.approval_mode = \"prompt\"\ntools.revise.approval_mode = \"prompt\"\n");
            }
            doc.append(&section)?;
            let parsed=parse(&doc.text)?;
            let server=parsed.get("mcp_servers").and_then(|s|s.get("hexmem")).ok_or_else(||anyhow::anyhow!("missing Codex server"))?;
            ensure!(server.get("command").and_then(toml_edit::Item::as_str)==spec.runtime.to_str(),"wrong effective Codex command");
            Ok(())
        })?;
        // Codex CLI's private user skill root is preferable to a user-wide
        // compatibility folder that other, unselected clients also discover.
        edits.skills(&dir.join("skills"), spec.mode)?;
        let override_path = dir.join("AGENTS.override.md");
        let instructions = if read_text(&override_path)?.is_some_and(|s| !s.trim().is_empty()) {
            override_path
        } else {
            dir.join("AGENTS.md")
        };
        edits.document(&instructions, "", |doc| {
            ensure!(
                !doc.text.contains("## HexMem project memory")
                    && !doc.text.contains("hexmem-recall"),
                "an existing Codex memory rule needs review"
            );
            doc.append(&format!(
                "\n<!-- hexmem:start -->\n{}<!-- hexmem:end -->\n",
                kit::policy(spec.mode)
            ))
        })?;
        Ok("Start a fresh Codex CLI session. Verify the server with codex mcp get hexmem and check /skills.".into())
    }
    fn probe(&self, t: &Target) -> Result<()> {
        for dir in std::env::current_dir()?.ancestors() {
            check_skills(&dir.join(".agents/skills"))?;
            let project = dir.join(".codex");
            if project != t.home {
                if let Some(text) = read_text(&project.join("config.toml"))? {
                    ensure!(
                        !has_config(&text)?,
                        "a project config overrides the Codex connection"
                    )
                }
                check_skills(&project.join("skills"))?;
            }
            if dir.join(".git").exists() {
                break;
            }
        }
        Ok(())
    }
}

pub(super) fn check_inverse(current: &str, clean: &str) -> Result<()> {
    let parse = |s: &str| {
        toml_edit::de::from_str::<serde_json::Value>(s)
            .map_err(|_| anyhow::anyhow!("review the Codex settings before disconnecting"))
    };
    let mut expected = parse(current)?;
    let after = parse(clean)?;
    super::remove_section(&mut expected, &after, "mcp_servers")?;
    ensure!(
        expected == after,
        "removing this table would move unrelated Codex settings"
    );
    Ok(())
}
