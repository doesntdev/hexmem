//! OpenCode v2: preserve JSONC and apply scoped permission rules after existing rules.
use super::{Adapter, Client, Document, Edits, Host, Install, Mode, Target, read_text};
use crate::setup::{host::location, kit};
use anyhow::{Context, Result, bail, ensure};
use jsonc_parser::{
    ParseOptions,
    ast::{Object, Value as Node},
    common::Ranged,
    parse_to_ast,
};
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
};

pub(super) struct OpenCode;
fn unique(n: &Node<'_>) -> Result<()> {
    if let Some(obj) = n.as_object() {
        let mut keys = HashSet::new();
        for p in &obj.properties {
            ensure!(keys.insert(p.name.as_str()), "duplicate JSONC key");
            unique(&p.value)?;
        }
    }
    if let Some(arr) = n.as_array() {
        for item in &arr.elements {
            unique(item)?;
        }
    }
    Ok(())
}
fn parse(text: &str) -> Result<Node<'_>> {
    let options = ParseOptions {
        allow_comments: true,
        allow_trailing_commas: true,
        allow_loose_object_property_names: false,
        allow_missing_commas: false,
        allow_single_quoted_strings: false,
        allow_hexadecimal_numbers: false,
        allow_unary_plus_numbers: false,
        allow_bare_decimal_point_numbers: false,
        allow_non_finite_numbers: false,
        allow_extended_string_escapes: false,
    };
    let v = parse_to_ast(text, &Default::default(), &options)
        .map_err(|_| anyhow::anyhow!("invalid OpenCode JSONC"))?
        .value
        .context("empty OpenCode file")?;
    ensure!(v.as_object().is_some(), "OpenCode config is not an object");
    unique(&v)?;
    Ok(v)
}
fn config(dir: &Path) -> Result<PathBuf> {
    let files = [
        dir.join("opencode.json"),
        dir.join("opencode.jsonc"),
        dir.join("config.json"),
    ];
    let found: Vec<_> = files.iter().filter(|p| p.exists()).collect();
    ensure!(
        found.len() <= 1,
        "several OpenCode configurations are active; choose one effective file first"
    );
    Ok(found.first().copied().unwrap_or(&files[1]).to_path_buf())
}
fn add_field(obj: &Object<'_>, key: &str, value: &Value) -> Result<(usize, String)> {
    ensure!(obj.get(key).is_none(), "OpenCode already defines {key}");
    let comma = if obj.properties.is_empty() { "" } else { "," };
    Ok((
        obj.range.start + 1,
        format!("\n  \"{key}\": {value}{comma}\n"),
    ))
}
fn conflicts(config: &Value) -> bool {
    config.get("permission").is_some()
        || config.get("permissions").is_some_and(|rules| {
            rules.as_array().is_none_or(|array| {
                array.iter().any(|rule| {
                    rule["action"].as_str().is_none_or(|a| {
                        a.starts_with("hexmem")
                            || a == "*"
                            || a.contains('?')
                            || a.starts_with('*')
                            || a.strip_suffix('*').is_some_and(|p| "hexmem".starts_with(p))
                    })
                })
            })
        })
}
fn configure(doc: &mut Document, spec: &Install<'_>) -> Result<()> {
    let node = parse(&doc.text)?;
    let top = node.as_object().context("expected JSONC object")?;
    let server = json!({"type":"local","command":[spec.runtime,"connect","--binding",spec.id],"enabled":true});
    let (offset, insert) = match top.get("mcp") {
        Some(p) => add_field(
            p.value.as_object().context("expected a local MCP map")?,
            "hexmem",
            &server,
        )?,
        None => add_field(top, "mcp", &json!({"hexmem":server}))?,
    };
    let mut expected: Value = node.into();
    expected["mcp"]["hexmem"] = server;
    doc.splice(offset, offset, &insert)?;
    if spec.mode != Mode::ReadOnly {
        ensure!(
            !conflicts(&expected),
            "review the existing OpenCode permission rules first, or choose read only"
        );
        let effect = if spec.mode == Mode::OnRequest {
            "ask"
        } else {
            "allow"
        };
        let rules = vec![
            json!({"action":"hexmem_remember","resource":"*","effect":effect}),
            json!({"action":"hexmem_revise","resource":"*","effect":effect}),
        ];
        let node = parse(&doc.text)?;
        let obj = node.as_object().context("expected object")?;
        let (offset, insert) = if let Some(p) = obj.get("permissions") {
            let arr = p
                .value
                .as_array()
                .context("OpenCode v2 permissions array required")?;
            let (pos, comma) = arr
                .elements
                .last()
                .map(|v| (v.end(), ","))
                .unwrap_or((arr.range.start + 1, ""));
            (
                pos,
                format!("{comma}\n    {},\n    {}\n", rules[0], rules[1]),
            )
        } else {
            add_field(obj, "permissions", &json!(rules))?
        };
        doc.splice(offset, offset, &insert)?;
        if expected.get("permissions").is_none() {
            expected["permissions"] = json!([]);
        }
        expected["permissions"]
            .as_array_mut()
            .context("invalid permissions")?
            .extend(rules);
    }
    let check: Value = parse(&doc.text)?.into();
    ensure!(check == expected, "cannot preserve OpenCode settings");
    Ok(())
}
impl Adapter for OpenCode {
    fn detect(&self, host: &Host) -> Result<Vec<Target>> {
        let config = location("XDG_CONFIG_HOME", host.home.join(".config"))?;
        let home = location("OPENCODE_CONFIG_DIR", config.join("opencode"))?;
        Ok(vec![Target::new(Client::OpenCode, home)])
    }
    fn existing(&self, t: &Target) -> Result<bool> {
        let Some(text) = read_text(&config(&t.home)?)? else {
            return Ok(false);
        };
        let data: Value = parse(&text)?.into();
        Ok(data.pointer("/mcp/hexmem").is_some())
    }
    fn plan(&self, spec: &Install<'_>, edits: &mut Edits) -> Result<String> {
        let dir = &spec.target.home;
        edits.document(&config(dir)?, "{}\n", |doc| configure(doc, spec))?;
        edits.document(&dir.join("AGENTS.md"), "", |doc| {
            ensure!(
                !doc.text.contains("## HexMem project memory"),
                "existing OpenCode memory policy"
            );
            doc.append(&format!(
                "\n<!-- hexmem:start -->\n{}<!-- hexmem:end -->\n",
                kit::policy(spec.mode)
            ))
        })?;
        edits.skills(&dir.join("skills"), spec.mode)?;
        Ok(
            "Start a new OpenCode session and check opencode mcp list and the enabled skills."
                .into(),
        )
    }
    fn probe(&self, t: &Target) -> Result<()> {
        ensure!(
            std::env::var_os("OPENCODE_CONFIG_CONTENT").is_none()
                && std::env::var_os("OPENCODE_CONFIG").is_none(),
            "OpenCode configuration override active; review it before setup"
        );
        for ancestor in std::env::current_dir()?.ancestors() {
            for dir in [ancestor.to_owned(), ancestor.join(".opencode")] {
                if dir == t.home {
                    continue;
                }
                for leaf in ["opencode.json", "opencode.jsonc"] {
                    if let Some(text) = read_text(&dir.join(leaf))? {
                        let obj: Value = parse(&text)?.into();
                        if obj.pointer("/mcp/hexmem").is_some() || conflicts(&obj) {
                            bail!("project OpenCode settings override this installation")
                        }
                    }
                }
            }
            for dir in [".opencode/skills", ".agents/skills", ".claude/skills"] {
                for skill in ["hexmem-recall", "hexmem-remember"] {
                    ensure!(
                        !ancestor
                            .join(dir)
                            .join(skill)
                            .join("SKILL.md")
                            .try_exists()?,
                        "existing skill may override OpenCode: {skill}"
                    );
                }
            }
        }
        Ok(())
    }
}

pub(super) fn check_inverse(current: &str, clean: &str, permissions: bool) -> Result<()> {
    let mut expected: Value = parse(current)?.into();
    let after: Value = parse(clean)?.into();
    super::remove_section(&mut expected, &after, "mcp")?;
    if permissions {
        let rules = expected
            .get_mut("permissions")
            .and_then(Value::as_array_mut)
            .context("changed permissions")?;
        for key in ["hexmem_remember", "hexmem_revise"] {
            let idx = rules
                .iter()
                .position(|v| v["action"] == key)
                .context("missing permission")?;
            rules.remove(idx);
        }
        if rules.is_empty() && after.get("permissions").is_none() {
            expected
                .as_object_mut()
                .context("invalid root")?
                .remove("permissions");
        }
    }
    ensure!(
        expected == after,
        "removing HexMem would affect unrelated OpenCode settings"
    );
    Ok(())
}
