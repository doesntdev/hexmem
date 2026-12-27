use std::{fs, process::Command};
#[test]
fn missing_run_evidence_cannot_be_reported_as_a_result() {
    let d = tempfile::tempdir().unwrap();
    fs::write(
        d.path().join("questions.jsonl"),
        include_bytes!("../fixtures/questions.jsonl"),
    )
    .unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_measure"))
        .args(["--suite", "mixed", "--corpus"])
        .arg(d.path())
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(out.stdout.is_empty());
    assert!(String::from_utf8_lossy(&out.stderr).contains("manifest"));
}

#[path = "support/measure.rs"]
mod setup;
use hexmem::metrics::evaluate;
#[test]
fn missing_duplicates_forged_citations_and_wrong_visibility_fail_closed() {
    let (m, q, s) = setup::fixture();
    let good = evaluate(&m, &q, &s).unwrap();
    assert_eq!(good["samples"], 36);
    assert_eq!(good["latency_ns"]["authorized:hot"]["n"], 9);
    assert!(evaluate(&m, &q, &s[1..]).is_err());
    let mut repeated = s.clone();
    repeated[0] = repeated[1].clone();
    assert!(evaluate(&m, &q, &repeated).is_err());
    for id in ["known", "denied", "conflict", "deleted", "unknown"] {
        let mut bad = s.clone();
        let item = bad
            .iter_mut()
            .find(|row| row.lane == "packet" && row.id == id)
            .unwrap();
        match id {
            "known" => item.citations.clear(),
            "conflict" => item.disputed = false,
            "unknown" => item.citations.push("imaginary".into()),
            _ => item.returned.push("other@1".into()),
        }
        assert!(evaluate(&m, &q, &bad).is_err());
    }
}
#[test]
fn a_missing_answer_cannot_count_as_a_warm_hit() {
    let (m, q, mut s) = setup::fixture();
    let miss = s
        .iter_mut()
        .find(|v| v.id == "miss" && v.lane == "authorized")
        .unwrap();
    miss.hit = true;
    assert!(evaluate(&m, &q, &s).is_err());
}
