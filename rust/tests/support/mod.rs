use hexmem::{Command, Config, Engine};
use tempfile::TempDir;

pub async fn open(dir: &TempDir) -> Engine {
    Engine::open(Config::new(dir.path().join("private")))
        .await
        .unwrap()
}

pub fn decision() -> Command {
    let text = "Make storage replaceable — so we can swap or build our own.\r\n";
    let start = text.find("so we").unwrap();
    Command {
        scope: "hexmem".into(),
        aliases: vec![],
        key: "discussion:7".into(),
        statement: "Use replaceable storage services".into(),
        origin: "discussion:7".into(),
        source: text.into(),
        rationale: Some(start..text.find('.').unwrap()),
        effective_from: Some(100),
    }
}
