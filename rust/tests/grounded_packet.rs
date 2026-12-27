mod support;
use support::{decision, open};
use tempfile::tempdir;
#[test]
fn plugin_advertises_targeted_retrieval_without_a_model() {
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_hexmem"))
        .args(["--root", "unused", "--scope", "demo", "tools"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let c: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(
        c["tools"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v["name"] == "contextualize")
    );
}

use hexmem::{
    CitationGenerator, Coverage, Error, Packet, Reason, Relation, Result, Span, WordVectors,
};
struct Invent;
impl CitationGenerator for Invent {
    fn generate(&self, _: &str, input: &[Packet]) -> Result<Vec<Span>> {
        let Reason::Documented { citation, .. } = &input[0].reason else {
            panic!()
        };
        let mut fake = citation.clone();
        fake.digest.push('0');
        Ok(vec![fake])
    }
}
struct Offline;
impl CitationGenerator for Offline {
    fn generate(&self, _: &str, _: &[Packet]) -> Result<Vec<Span>> {
        Err(Error::Unavailable)
    }
}

#[tokio::test]
async fn paraphrase_returns_a_cited_decision_and_explicit_dissent_not_an_unlinked_motive() {
    let d = tempdir().unwrap();
    let e = open(&d).await;
    let a = e.owner();
    let r = e.remember(&a, decision()).await.unwrap().reference;
    let mut n = decision();
    n.statement = "Counterevidence".into();
    n.key = "dispute".into();
    n.source = "Storage vendor won't allow migration".into();
    n.rationale = Some(0..n.source.len());
    let dissent = e.remember(&a, n).await.unwrap().reference;
    e.link(&a, &r, Relation::ContradictedBy, &dissent)
        .await
        .unwrap();
    let mut lead = decision();
    lead.key = "lead".into();
    lead.statement = "Supplier".into();
    lead.rationale = None;
    let other = e.remember(&a, lead).await.unwrap().reference;
    let model = WordVectors::load(
        b"storage 1 0\ninterchangeable 1 0\nsupplier 0.6 0.8\ncounterevidence 0 1",
    )
    .unwrap();
    e.index_pending(&a, "hexmem", &model, 16).await.unwrap();
    let packet = e
        .contextualize(
            &a,
            "hexmem",
            "interchangeable",
            Some(&model),
            Some(&Offline),
        )
        .await
        .unwrap();
    assert_eq!(packet.semantic, Coverage::Ready);
    assert!(packet.generated.is_empty());
    let main = &packet.matches[0];
    assert_eq!(main.decision.record.reference, r);
    assert_eq!(main.opposing[0].record.reference, dissent);
    assert!(
        matches!(&main.decision.reason,Reason::Documented{quote,..} if quote=="so we can swap or build our own")
    );
    assert!(
        packet
            .matches
            .iter()
            .any(|m| m.decision.record.reference == other && m.decision.reason == Reason::Unknown)
    );
    assert!(matches!(
        e.contextualize(&a, "hexmem", "storage", Some(&model), Some(&Invent))
            .await,
        Err(Error::Integrity)
    ));
    let raw = e
        .contextualize(&a, "hexmem", "storage", None, None)
        .await
        .unwrap();
    assert_eq!(raw.semantic, Coverage::Unavailable);
    assert_eq!(raw.matches[0].decision.record.reference, r);
}
