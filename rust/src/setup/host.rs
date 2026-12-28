//! Locate only the user directories we actually need. No project or chat scan.
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    env,
    ffi::OsStr,
    path::{Component, Path, PathBuf},
};

#[derive(Clone, Debug)]
pub(crate) struct Host {
    pub home: PathBuf,
    pub data: PathBuf,
}

pub(super) fn absolute(p: &Path) -> bool {
    #[cfg(windows)]
    {
        use std::path::Prefix;
        if !matches!(p.components().next(),Some(Component::Prefix(prefix)) if matches!(prefix.kind(),Prefix::Disk(_)|Prefix::VerbatimDisk(_)))
        {
            return false;
        }
    }
    p.is_absolute()
        && !p
            .components()
            .any(|c| matches!(c, Component::ParentDir | Component::CurDir))
        && p.to_str().is_some_and(|s| !s.chars().any(char::is_control))
}

pub(super) fn location(var: &str, fallback: PathBuf) -> Result<PathBuf> {
    let path = env::var_os(var)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or(fallback);
    ensure!(
        absolute(&path),
        "{var} must be an absolute local path without control characters"
    );
    Ok(path)
}

impl Host {
    pub fn discover() -> Result<Self> {
        let key = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
        let home = location(key, PathBuf::new())
            .context("cannot determine the current user's home directory")?;
        let data = if cfg!(windows) {
            location("LOCALAPPDATA", home.join("AppData/Local"))?.join("HexMem")
        } else if cfg!(target_os = "macos") {
            home.join("Library/Application Support/HexMem")
        } else {
            location("XDG_DATA_HOME", home.join(".local/share"))?.join("hexmem")
        };
        Ok(Self { home, data })
    }
    /// Clients may sanitize XDG_DATA_HOME before starting a local server. A
    /// staged executable is tied to its own verified version directory. Never
    /// search other accounts, fall through to a same-named store, or create one.
    pub fn for_connection(id: &str) -> Result<Self> {
        ensure!(crate::managed::valid_id(id), "invalid binding id");
        let mut host = Self::discover()?;
        let exe = env::current_exe()?;
        if let Some(versions) = exe.parent().and_then(Path::parent)
            && versions.file_name() == Some(OsStr::new("versions"))
            && let Some(data) = versions.parent()
            && data
                .file_name()
                .is_some_and(|name| name == "hexmem" || name == "HexMem")
        {
            ensure!(
                data.starts_with(&host.home) || data == host.data,
                "installer is outside the current account"
            );
            super::transaction::check_dir(data, true)?;
            host.data = data.to_owned();
            let path = super::receipt::path(&host, id);
            let text =
                super::transaction::read_text(&path)?.context("missing registration receipt")?;
            let receipt = super::receipt::Receipt::parse(&text, &host, id)?;
            ensure!(
                receipt.active
                    && same_file::is_same_file(&receipt.runtime, &exe)?
                    && super::runtime::file_hash(&exe)? == receipt.digest,
                "this registration does not match the installed version"
            );
        }
        Ok(host)
    }
    pub fn shown_command(&self, path: &Path) -> String {
        let path = path.to_string_lossy();
        if cfg!(windows) {
            format!("& '{}'", path.replace('\'', "''"))
        } else {
            format!("'{}'", path.replace('\'', "'\\''"))
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum Client {
    Hermes,
    Codex,
    OpenCode,
    Claude,
    Manual,
    Cli,
}
impl Client {
    pub fn label(self) -> &'static str {
        match self {
            Self::Hermes => "Hermes",
            Self::Codex => "Codex CLI",
            Self::OpenCode => "OpenCode",
            Self::Claude => "Claude Code",
            Self::Manual => "Other local MCP app",
            Self::Cli => "Install CLI only",
        }
    }
    pub fn slug(self) -> &'static str {
        match self {
            Self::Hermes => "hermes",
            Self::Codex => "codex",
            Self::OpenCode => "opencode",
            Self::Claude => "claude",
            Self::Manual => "manual",
            Self::Cli => "cli",
        }
    }
    pub fn installed(self) -> bool {
        let Some(path) = env::var_os("PATH") else {
            return false;
        };
        env::split_paths(&path)
            .filter(|p| p.is_absolute())
            .any(|dir| {
                let suffixes: &[&str] = if cfg!(windows) {
                    &[".exe", ".cmd", ".bat"]
                } else {
                    &[""]
                };
                suffixes
                    .iter()
                    .any(|s| dir.join(format!("{}{s}", self.slug())).is_file())
            })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum Mode {
    ReadOnly,
    OnRequest,
    Confirmed,
}
impl Mode {
    pub fn label(self) -> &'static str {
        match self {
            Self::ReadOnly => "Read only",
            Self::OnRequest => "Save when I ask · approve each write",
            Self::Confirmed => "Save confirmed decisions automatically",
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub(super) enum State {
    Detected,
    Missing,
    Managed,
    Existing,
    Conflict,
    Available,
}
impl State {
    pub fn label(self) -> &'static str {
        match self {
            Self::Detected => "detected",
            Self::Missing => "not found · locate",
            Self::Existing => "already configured · keep",
            Self::Managed => "configured · manage",
            Self::Conflict => "conflict · review",
            Self::Available => "available",
        }
    }
}
#[derive(Debug, Clone)]
pub(super) struct Target {
    pub client: Client,
    pub profile: String,
    pub home: PathBuf,
    pub state: State,
}
impl Target {
    pub fn new(client: Client, home: PathBuf) -> Self {
        let state = if matches!(client, Client::Cli | Client::Manual) {
            State::Available
        } else if home.is_dir() || client.installed() {
            State::Detected
        } else {
            State::Missing
        };
        Self {
            client,
            home,
            profile: String::new(),
            state,
        }
    }
    pub fn label(&self) -> String {
        if self.profile.is_empty() {
            self.client.label().into()
        } else if self.client == Client::Manual {
            self.profile.clone()
        } else {
            format!("{} / {}", self.client.label(), self.profile)
        }
    }
    pub fn id(&self) -> String {
        let mut sum = Sha256::new();
        for field in [
            OsStr::new(self.client.slug()),
            OsStr::new(&self.profile),
            self.home.as_os_str(),
        ] {
            sum.update(field.as_encoded_bytes());
            sum.update([0]);
        }
        format!("{:x}", sum.finalize())
    }
}

impl Target {
    pub fn modes(&self) -> Vec<Mode> {
        match self.client {
            Client::Cli | Client::Manual => vec![Mode::ReadOnly],
            Client::Claude => vec![Mode::ReadOnly, Mode::Confirmed],
            Client::Hermes | Client::Codex | Client::OpenCode => {
                vec![Mode::OnRequest, Mode::ReadOnly, Mode::Confirmed]
            }
        }
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    #[test]
    fn local_drives_not_network_shares() {
        assert!(absolute(Path::new(r"C:\Users\Demo\AppData\Local")));
        assert!(!absolute(Path::new(r"\\server\share\config")));
        assert!(!absolute(Path::new(r"\\?\UNC\server\share\config")));
    }
}
