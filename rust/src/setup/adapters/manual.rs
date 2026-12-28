//! Import recipes, not native installs. One independent binding per selected app.
use super::{Adapter, Client, Edits, Host, Install, Mode, Target};
use crate::setup::kit;
use anyhow::{Result, ensure};
use serde_json::json;

pub(super) struct Manual;
const APPS: &[(&str, &str)] = &[
    (
        "Cursor",
        "Add the hexmem server in Cursor’s MCP settings or your personal .cursor/mcp.json.",
    ),
    (
        "Gemini CLI",
        "Add the hexmem server to mcpServers in your personal Gemini CLI settings.json. Check it with /mcp.",
    ),
    (
        "VS Code / Copilot",
        "Use Copilot Global on the host that runs the session. Merge into $COPILOT_HOME/mcp-config.json, or ~/.copilot/mcp-config.json. This is the native Copilot format, not editor-managed .vscode/mcp.json.",
    ),
    (
        "OpenClaw",
        "Merge the entry under mcp.servers in the active OpenClaw configuration. This uses local stdio, not the legacy HexMem v2 plugin.",
    ),
    (
        "Claude Desktop",
        "Use the desktop app's developer settings to add the entry to mcpServers in claude_desktop_config.json. This is a manual connection, not a signed desktop extension.",
    ),
    (
        "",
        "Use the command and separate argument list in the MCP settings of your local app.",
    ),
];
impl Adapter for Manual {
    fn detect(&self, host: &Host) -> Result<Vec<Target>> {
        Ok(APPS
            .iter()
            .map(|&(name, _)| {
                let mut t = Target::new(Client::Manual, host.data.clone());
                t.profile = name.into();
                t
            })
            .collect())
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
        let app = spec.target.profile.as_str();
        let Some(&(_, guide)) = APPS.iter().find(|(name, _)| *name == app) else {
            anyhow::bail!("unknown import format")
        };
        let dir = spec.host.data.join("manual").join(&spec.id);
        let path = dir.join("mcp.json");
        let mut config = spec.export();
        if app == "OpenClaw" {
            config = json!({"mcp":{"servers":config["mcpServers"]}});
        }
        if app == "VS Code / Copilot" {
            config["mcpServers"]["hexmem"]["type"] = json!("stdio");
            config["mcpServers"]["hexmem"]["tools"] = json!([
                "contextualize",
                "inspect",
                "search",
                "recall",
                "resolve",
                "explain",
                "context",
                "expand",
                "index_status"
            ]);
        }
        edits.exclusive(&path, serde_json::to_string_pretty(&config)?)?;
        let instructions = format!(
            "# {} · manual connection\n\n{guide} Merge only the named entry; do not replace other settings. Reload the client and check its tool list. For hosts with skills, import the recall folder with its references. Otherwise supply the following rule through the host's instruction channel.\n\n{}",
            spec.target.label(),
            kit::policy(spec.mode)
        );
        edits.exclusive(&dir.join("instructions.md"), instructions)?;
        edits.skills(&dir.join("skills"), spec.mode)?;
        Ok(format!(
            "Manual import required · {}\n    {guide}",
            path.display()
        ))
    }
}
