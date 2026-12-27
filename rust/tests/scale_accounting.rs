#[path = "support/measure.rs"]
mod setup;
use sha2::{Digest, Sha256};
use std::fs;
#[test]
fn scale_report_rejects_hot_only_workloads_before_examining_user_data() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let labels = include_bytes!("../fixtures/questions.jsonl");
    let (mut m, _, samples) = setup::fixture();
    m.questions_sha256 = format!("{:x}", Sha256::digest(labels));
    fs::write(root.join("questions.jsonl"), labels).unwrap();
    fs::write(root.join("manifest.json"), serde_json::to_vec(&m).unwrap()).unwrap();
    let rows = samples
        .into_iter()
        .map(|s| serde_json::to_string(&s).unwrap())
        .collect::<Vec<_>>()
        .join("\n");
    fs::write(root.join("samples.jsonl"), rows).unwrap();
    let result = hexmem::metrics::report(root, "scale");
    assert_eq!(result.unwrap_err(), "incomplete scale workloads");
}

fn source(root: &std::path::Path, p: &str, data: &[u8]) {
    let dir = root.join("sources").join(p);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join(format!("{:x}", Sha256::digest(data))), data).unwrap();
}
#[test]
fn distinct_logical_bytes_do_not_include_padding_or_repeated_blocks() {
    use hexmem::metrics::distinct_sources;
    let d = tempfile::tempdir().unwrap();
    let parts = vec!["p".into(), "q".into()];
    source(d.path(), "p", b"alpha");
    source(d.path(), "p", b"alpha  \n\0");
    source(d.path(), "q", b"alpha");
    source(d.path(), "q", b"bravo");
    let inventory = distinct_sources(d.path(), &parts).unwrap();
    assert_eq!(inventory.bytes, 10);
    assert_eq!(inventory.files, 4);
    assert!(distinct_sources(d.path(), &["p".into(), "missing".into()]).is_err());
    assert!(distinct_sources(d.path(), &["p".into(), "../q".into()]).is_err());
    let f = d
        .path()
        .join("sources/q")
        .join(format!("{:x}", Sha256::digest(b"bravo")));
    fs::write(f, b"altered").unwrap();
    assert!(distinct_sources(d.path(), &parts).is_err());
}
#[test]
fn two_active_partitions_are_not_a_terabyte() {
    let d = tempfile::tempdir().unwrap();
    let (mut m, _, mut s) = setup::fixture();
    m.partitions = vec!["p".into(), "q".into()];
    m.source_bytes = 10;
    m.records = 2;
    source(d.path(), "p", b"alpha");
    source(d.path(), "q", b"bravo");
    for (i, row) in s.iter_mut().enumerate() {
        row.workload = ["cold", "cold", "hot", "skewed", "updates", "restart"][(i / 4) % 6].into();
        if i / 4 == 1 {
            row.partition = "q".into()
        }
    }
    assert_eq!(
        hexmem::metrics::scale(d.path(), &m, &s).unwrap_err(),
        "distinct volume below one terabyte"
    );
    m.source_bytes = 1_000_000_000_000;
    assert_eq!(
        hexmem::metrics::scale(d.path(), &m, &s).unwrap_err(),
        "source inventory mismatch"
    );
}
