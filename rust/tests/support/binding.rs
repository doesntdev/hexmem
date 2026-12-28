//! Drive the same numbered wizard and stdio commands that users run.
#![allow(dead_code)]
use portable_pty::{CommandBuilder, PtySize, native_pty_system};
use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, ChildStdout, Command, Stdio},
    sync::mpsc,
    time::Duration,
};

pub fn data(home: &Path) -> PathBuf {
    home.join(if cfg!(windows) {
        "Local/HexMem"
    } else if cfg!(target_os = "macos") {
        "Library/Application Support/HexMem"
    } else {
        ".local/share/hexmem"
    })
}
pub fn vars(home: &Path) -> Vec<(&'static str, PathBuf)> {
    let mut v = vec![
        ("HOME", home.to_owned()),
        ("USERPROFILE", home.to_owned()),
        ("PATH", home.join("bin")),
        ("LOCALAPPDATA", home.join("Local")),
        ("APPDATA", home.join("Roaming")),
        ("TMPDIR", home.join("tmp")),
        ("TMP", home.join("tmp")),
        ("TEMP", home.join("tmp")),
    ];
    for key in ["SystemRoot", "WINDIR"] {
        if let Some(p) = std::env::var_os(key) {
            v.push((key, p.into()));
        }
    }
    v
}
pub fn home() -> tempfile::TempDir {
    let t = tempfile::Builder::new()
        .prefix("HexMem user Ω ")
        .tempdir()
        .unwrap();
    fs::create_dir(t.path().join("bin")).unwrap();
    fs::create_dir(t.path().join("tmp")).unwrap();
    fs::write(t.path().join("bin/hexmem"), "v2").unwrap();
    t
}
pub fn command(home: &Path) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_hexmem"));
    c.env_clear().current_dir(home).envs(vars(home));
    c
}

/// Use @label|label to choose the visible numbered rows, never fixed offsets.
pub fn dialog(home: &Path, op: &str, answers: &[&str]) -> (u32, String) {
    let pair = native_pty_system()
        .openpty(PtySize {
            rows: 42,
            cols: 140,
            pixel_width: 0,
            pixel_height: 0,
        })
        .unwrap();
    let mut cmd = CommandBuilder::new(env!("CARGO_BIN_EXE_hexmem"));
    cmd.env_clear();
    for (k, v) in vars(home) {
        cmd.env(k, v);
    }
    cmd.cwd(home);
    cmd.args([op, "--plain"]);
    let mut child = pair.slave.spawn_command(cmd).unwrap();
    drop(pair.slave);
    let mut reader = pair.master.try_clone_reader().unwrap();
    let mut writer = pair.master.take_writer().unwrap();
    let (tx, rx) = mpsc::channel();
    let thread = std::thread::spawn(move || {
        let mut buf = [0; 2048];
        while let Ok(n) = reader.read(&mut buf) {
            if n == 0 || tx.send(buf[..n].to_vec()).is_err() {
                break;
            }
        }
    });
    let mut text = Vec::new();
    let mut pos = 0;
    let mut reply = answers.iter();
    let mut cause = None;
    loop {
        match rx.recv_timeout(Duration::from_secs(30)) {
            Ok(bytes) => {
                text.extend_from_slice(&bytes);
                if text.ends_with(b"> ") {
                    let Some(&input) = reply.next() else {
                        cause = Some("unexpected prompt");
                        break;
                    };
                    let screen = String::from_utf8_lossy(&text[pos..]);
                    let line = if let Some(s) = input.strip_prefix('@') {
                        let choices: Option<Vec<_>> = s
                            .split('|')
                            .map(|label| {
                                screen.lines().find_map(|l| {
                                    let (n, row) = l.trim_start().split_once(". ")?;
                                    if row
                                        .trim_start_matches(['[', ']', 'x', ' '])
                                        .starts_with(label)
                                        && n.parse::<usize>().is_ok()
                                    {
                                        Some(n)
                                    } else {
                                        None
                                    }
                                })
                            })
                            .collect();
                        let Some(indices) = choices else {
                            cause = Some("missing menu item");
                            break;
                        };
                        indices.join(",")
                    } else {
                        input.to_owned()
                    };
                    pos = text.len();
                    if writeln!(writer, "{line}").is_err() {
                        cause = Some("closed terminal");
                        break;
                    }
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                cause = Some("timeout");
                break;
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
    if cause.is_some() {
        let _ = child.kill();
    }
    drop(writer);
    drop(pair.master);
    let status = child.wait().unwrap();
    thread.join().unwrap();
    let text = String::from_utf8_lossy(&text).to_string();
    assert!(cause.is_none(), "{cause:?}: {text}");
    assert_eq!(reply.count(), 0, "{text}");
    (status.exit_code(), text)
}
pub fn setup(home: &Path, answers: &[&str]) -> String {
    let (code, text) = dialog(home, "setup", answers);
    assert_eq!(code, 0, "{text}");
    text
}
pub fn inventory(home: &Path) -> Value {
    let o = command(home)
        .args(["setup", "--dry-run", "--json"])
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    serde_json::from_slice(&o.stdout).unwrap()
}
pub fn target_id(home: &Path, label: &str) -> String {
    inventory(home)["targets"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["name"] == label)
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .into()
}

pub const SAVE: &str = "Payroll imports the CSV every Friday.";
pub fn intent() -> Value {
    json!({"key":"test-entry","origin":"meeting","statement":"Keep CSV export","source":SAVE,"quote":SAVE})
}

pub struct Wire {
    pub child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
}
impl Wire {
    pub fn raw(mut cmd: Command) -> Self {
        let mut child = cmd
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let stdin = child.stdin.take().unwrap();
        let stdout = BufReader::new(child.stdout.take().unwrap());
        Self {
            child,
            stdin,
            stdout,
        }
    }
    pub fn launch(cmd: Command) -> Self {
        let mut w = Self::raw(cmd);
        let init=w.rpc("initialize",json!({"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"test","version":"1"}}));
        assert_eq!(init["protocolVersion"], "2025-06-18");
        w.send(json!({"jsonrpc":"2.0","method":"notifications/initialized"}));
        w
    }
    pub fn send(&mut self, v: Value) {
        writeln!(self.stdin, "{v}").unwrap();
        self.stdin.flush().unwrap();
    }
    pub fn ask(&mut self, v: Value) -> Value {
        self.send(v);
        let mut line = String::new();
        assert_ne!(self.stdout.read_line(&mut line).unwrap(), 0);
        serde_json::from_str(&line).unwrap()
    }
    pub fn rpc(&mut self, method: &str, params: Value) -> Value {
        let v = self.ask(json!({"jsonrpc":"2.0","id":1,"method":method,"params":params}));
        assert!(v.get("error").is_none(), "{v}");
        v["result"].clone()
    }
    pub fn call(&mut self, name: &str, args: Value) -> Value {
        self.rpc("tools/call", json!({"name":name,"arguments":args}))
    }
    pub fn tool(&mut self, name: &str, args: Value) -> Value {
        let v = self.call(name, args);
        assert_eq!(v["isError"], false, "{v}");
        serde_json::from_str(v["content"][0]["text"].as_str().unwrap()).unwrap()
    }
}
impl Drop for Wire {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
pub fn client(home: &Path, id: &str) -> Wire {
    let mut cmd = command(home);
    cmd.args(["connect", "--binding", id]);
    Wire::launch(cmd)
}

/// A host-owned fixture provisioned via the public embedded API. Not a production flag.
pub async fn fixture_binding(home: &Path, writable: bool) -> String {
    use hexmem::{Config, Engine, Rights};
    let id = if writable { "a" } else { "b" }.repeat(64);
    let base = data(home);
    let root = base.join("stores").join(&id);
    let mut dir = fs::DirBuilder::new();
    dir.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        dir.mode(0o700);
    }
    dir.create(&base).unwrap();
    #[cfg(windows)]
    restrict(home, false);
    dir.create(base.join("bindings")).unwrap();
    dir.create(&root).unwrap();
    let e = Engine::open(Config::new(&root)).await.unwrap();
    let a = e.principal("agent").unwrap();
    e.set_grant(
        &e.owner(),
        &id,
        &a,
        if writable {
            Rights::WRITE
        } else {
            Rights::READ
        },
    )
    .await
    .unwrap();
    let b = json!({"id":id,"mode":if writable{"confirmed"}else{"read-only"},"enabled":writable,"generation":1});
    fs::write(
        base.join("bindings").join(format!("{id}.json")),
        b.to_string(),
    )
    .unwrap();
    id
}

#[cfg(windows)]
pub fn restrict(home: &Path, public: bool) {
    use windows_permissions::{
        constants::{SeObjectType::SE_FILE_OBJECT, SecurityInformation as Info},
        utilities::current_process_sid,
        wrappers::*,
    };
    let sid = current_process_sid().unwrap();
    let extra = if public { "(A;OICI;GR;;;WD)" } else { "" };
    let sd = ConvertStringSecurityDescriptorToSecurityDescriptor(&format!(
        "D:P(A;OICI;FA;;;{sid}){extra}"
    ))
    .unwrap();
    SetNamedSecurityInfo(
        &data(home),
        SE_FILE_OBJECT,
        Info::Dacl | Info::ProtectedDacl,
        None,
        None,
        sd.dacl(),
        None,
    )
    .unwrap();
}
