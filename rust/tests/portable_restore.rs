mod support;
use support::{decision, open};
use tempfile::tempdir;
#[tokio::test]
async fn trusted_local_operator_can_write_a_private_export() {
    let d = tempdir().unwrap();
    let e = open(&d).await;
    let a = e.owner();
    e.remember(&a, decision()).await.unwrap();
    drop(e);
    let file = d.path().join("snapshot.json");
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_hexmem"))
        .arg("--root")
        .arg(d.path().join("private"))
        .args(["--scope", "hexmem", "--snapshot"])
        .arg(&file)
        .arg("export")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let json: serde_json::Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    assert_eq!(json["version"], 1);
    assert_eq!(json["scope"], "hexmem");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(file.metadata().unwrap().permissions().mode() & 0o077, 0);
    }
}

use hexmem::{AsOf, Config, Engine, Reason, Relation, Rights};
#[tokio::test]
async fn restore_rebuilds_search_and_preserves_citations_but_not_capabilities() {
    let d = tempdir().unwrap();
    let e = open(&d).await;
    let a = e.owner();
    let reader = e.principal("reader").unwrap();
    e.set_grant(&a, "hexmem", &reader, Rights::READ)
        .await
        .unwrap();
    let x = e.remember(&a, decision()).await.unwrap().reference;
    let mut c = decision();
    c.key = "correction".into();
    c.aliases = vec!["storage policy".into()];
    let y = e.revise(&a, &x, c).await.unwrap().reference;
    let mut c = decision();
    c.key = "b".into();
    let z = e.remember(&a, c.clone()).await.unwrap().reference;
    e.link(&a, &y, Relation::SupportedBy, &z).await.unwrap();
    c.scope = "other".into();
    c.statement = "ThisMustNotEscape".into();
    e.remember(&a, c).await.unwrap();
    assert!(e.export_scope(&reader, "hexmem").await.is_err());
    let bytes = e.export_scope(&a, "hexmem").await.unwrap();
    assert!(
        !std::str::from_utf8(&bytes)
            .unwrap()
            .contains("ThisMustNotEscape")
    );
    let dest = d.path().join("restored");
    e.restore_scope(&a, "hexmem", &bytes, &dest).await.unwrap();
    assert!(e.restore_scope(&a, "hexmem", &bytes, &dest).await.is_err());
    let other = Engine::open(Config::new(&dest)).await.unwrap();
    let b = other.owner();
    assert!(
        other
            .explain(&other.principal("reader").unwrap(), &x)
            .await
            .is_err()
    );
    assert_eq!(
        other
            .resolve_alias(&b, &["hexmem"], "storage policy")
            .await
            .unwrap(),
        y
    );
    assert_eq!(other.walk(&b, &y, 4).await.unwrap().edges[0].object, z);
    let Reason::Documented { citation, .. } = other.explain(&b, &x).await.unwrap().reason else {
        panic!()
    };
    assert_eq!(
        other.inspect(&b, &citation).await.unwrap(),
        b"so we can swap or build our own"
    );
    assert_eq!(
        other
            .recall(&b, &x.address, AsOf::Current)
            .await
            .unwrap()
            .reference,
        y
    );
    assert!(e.explain(&a, &x).await.is_ok());
}
#[tokio::test]
async fn altered_unattested_or_stale_snapshots_cannot_be_activated() {
    let d = tempdir().unwrap();
    let e = open(&d).await;
    let a = e.owner();
    let x = e.remember(&a, decision()).await.unwrap().reference;
    let bytes = e.export_scope(&a, "hexmem").await.unwrap();
    let dest = d.path().join("dest");
    let mut corrupt = bytes.clone();
    corrupt.push(b' ');
    assert!(
        e.restore_scope(&a, "hexmem", &corrupt, &dest)
            .await
            .is_err()
    );
    let foreign = tempdir().unwrap();
    let f = open(&foreign).await;
    assert!(
        f.restore_scope(&f.owner(), "hexmem", &bytes, &dest)
            .await
            .is_err()
    );
    e.forget(&a, &x).await.unwrap();
    assert!(e.restore_scope(&a, "hexmem", &bytes, &dest).await.is_err());
    assert!(!dest.exists());
    assert!(e.explain(&a, &x).await.is_err());
    let fresh = e.export_scope(&a, "hexmem").await.unwrap();
    e.restore_scope(&a, "hexmem", &fresh, &dest).await.unwrap();
    let restored = Engine::open(Config::new(&dest)).await.unwrap();
    assert!(
        restored
            .remember(&restored.owner(), decision())
            .await
            .is_err()
    );
}

#[tokio::test]
async fn damaged_source_or_missing_reference_cannot_be_blessed_as_a_backup() {
    for statement in ["UPDATE sources SET digest='damaged'", "DELETE FROM sources"] {
        let d = tempdir().unwrap();
        let e = open(&d).await;
        e.remember(&e.owner(), decision()).await.unwrap();
        drop(e);
        let path = d.path().join("private/hexmem.db");
        let db = turso::Builder::new_local(path.to_str().unwrap())
            .build()
            .await
            .unwrap()
            .connect()
            .unwrap();
        db.execute("PRAGMA foreign_keys=OFF", ()).await.unwrap();
        db.execute(statement, ()).await.unwrap();
        drop(db);
        let e = open(&d).await;
        assert!(e.export_scope(&e.owner(), "hexmem").await.is_err());
    }
}
