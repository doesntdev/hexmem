//! Claude Code can enable the local plugin without sharing .claude/skills
//! with other clients. Only Claude itself records native user consent.
use super::{Adapter, Client, Edits, Host, Install, Target, read_text};
use crate::setup::{host::location, kit};
use anyhow::{Result, ensure};
use serde_json::{Value, json};
use std::path::Path;

pub(super) struct ClaudeCode;
const NAME: &str = "hexmem@hexmem-local";
fn document(path: &Path) -> Result<Value> {
    let Some(text) = read_text(path)? else {
        return Ok(json!({}));
    };
    serde_json::from_str(&text)
        .map_err(|_| anyhow::anyhow!("cannot safely inspect Claude Code settings"))
}
fn existing_server(home: &Path) -> Result<bool> {
    let config = if home.file_name().is_some_and(|s| s == ".claude") {
        home.with_extension("json")
    } else {
        home.join(".claude.json")
    };
    let value = document(&config)?;
    Ok(value.pointer("/mcpServers/hexmem").is_some())
}
impl Adapter for ClaudeCode {
    fn detect(&self, host: &Host) -> Result<Vec<Target>> {
        Ok(vec![Target::new(
            Client::Claude,
            location("CLAUDE_CONFIG_DIR", host.home.join(".claude"))?,
        )])
    }
    fn existing(&self, t: &Target) -> Result<bool> {
        let config = document(&t.home.join("settings.json"))?;
        Ok(existing_server(&t.home)?
            || config
                .get("enabledPlugins")
                .and_then(Value::as_object)
                .is_some_and(|v| v.keys().any(|n| n.starts_with("hexmem@"))))
    }
    fn plan(&self, spec: &Install<'_>, edits: &mut Edits) -> Result<String> {
        let market = spec.host.data.join("bundles").join(&spec.id);
        let root = market.join("plugins/hexmem");
        let manifest = json!({"name":"hexmem","version":env!("CARGO_PKG_VERSION"),"description":"Remember approved decisions and verify their reasons."});
        let catalog = json!({"name":"hexmem-local","owner":{"name":"HexMem"},"plugins":[{"name":"hexmem","source":"./plugins/hexmem","description":"Local HexMem for this account"}]});
        for (path, item) in [
            (market.join(".claude-plugin/marketplace.json"), catalog),
            (root.join(".claude-plugin/plugin.json"), manifest),
            (root.join(".mcp.json"), spec.export()),
        ] {
            edits.exclusive(&path, serde_json::to_string_pretty(&item)?)?;
        }
        edits.skills(&root.join("skills"), spec.mode)?;
        let policy = format!(
            "---\nname: hexmem-policy\ndescription: Use when prior work or confirmed decisions affect a task.\n---\n\n{}",
            kit::policy(spec.mode)
        );
        edits.exclusive(&root.join("skills/hexmem-policy/SKILL.md"), policy)?;
        let mut arg = spec.host.shown_command(&market);
        if cfg!(windows) {
            arg = arg.trim_start_matches("& ").to_owned()
        }
        Ok(format!(
            "Approval required. Run in your terminal:\n    claude plugin marketplace add {arg}\n    claude plugin install {NAME}\n    Restart Claude Code, then check /mcp and the enabled skills."
        ))
    }
    fn approved(&self, t: &Target) -> Result<bool> {
        let cfg = document(&t.home.join("settings.json"))?;
        Ok(cfg["enabledPlugins"][NAME] == true)
    }
    fn probe(&self, t: &Target) -> Result<()> {
        ensure!(
            !existing_server(&t.home)?,
            "Claude Code already has a directly configured HexMem server"
        );
        let cfg = document(&t.home.join("settings.json"))?;
        ensure!(
            !cfg.get("enabledPlugins")
                .and_then(Value::as_object)
                .is_some_and(|m| m.keys().any(|k| k.starts_with("hexmem@") && k != NAME)),
            "conflicting Claude Code plugin"
        );
        for dir in std::env::current_dir()?.ancestors() {
            ensure!(
                document(&dir.join(".mcp.json"))?
                    .pointer("/mcpServers/hexmem")
                    .is_none(),
                "project already configures a HexMem server"
            );
            let project = dir.join(".claude");
            if project != t.home {
                for file in ["settings.json", "settings.local.json"] {
                    ensure!(
                        document(&project.join(file))?
                            .get("enabledPlugins")
                            .and_then(Value::as_object)
                            .is_none_or(|v| v.keys().all(|k| !k.starts_with("hexmem@"))),
                        "Claude Code project overrides plugin settings"
                    );
                }
            }
            if dir.join(".git").exists() {
                break;
            }
        }
        Ok(())
    }
}
