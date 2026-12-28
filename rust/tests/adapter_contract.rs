#[path = "support/exact_index.rs"]
mod exact_index;
use exact_index::Exact;
use hexmem::{
    CandidateIndex, Command, Config, Embedding, Engine, Error, IndexFactory, Result, WordVectors,
};
use tempfile::tempdir;
fn cmd(key: &str, word: &str) -> Command {
    Command {
        scope: "A".into(),
        origin: "local".into(),
        key: key.into(),
        statement: word.into(),
        aliases: vec![],
        source: word.into(),
        rationale: None,
        effective_from: None,
    }
}
#[tokio::test]
async fn same_directory_switches_backends_without_rewriting_memories() {
    let d = tempdir().unwrap();
    let config = Config::new(d.path().join("store"));
    let model = WordVectors::load(b"left 1 0\nright -1 0\nup 0 1").unwrap();
    let e = Engine::open(config.clone()).await.unwrap();
    let a = e.owner();
    let x = e.remember(&a, cmd("1", "left")).await.unwrap().reference;
    let y = e.remember(&a, cmd("2", "right")).await.unwrap().reference;
    let mut foreign = cmd("3", "left");
    foreign.scope = "B".into();
    e.remember(&a, foreign).await.unwrap();
    e.index_pending(&a, "A", &model, 8).await.unwrap();
    e.index_pending(&a, "B", &model, 8).await.unwrap();
    drop(e);
    for c in [config.clone(), config.clone().with_index(Exact)] {
        let e = Engine::open(c).await.unwrap();
        let a = e.owner();
        let page = e.semantic_search(&a, "A", &model, "left", 4).await.unwrap();
        assert_eq!(page.hits.len(), 2);
        assert_eq!(page.hits[0].reference, x);
        assert!(page.hits[0].score > 0.99);
        assert!(page.hits[1].score < -0.99);
        assert!(
            e.semantic_search(&e.principal("reader").unwrap(), "B", &model, "left", 4)
                .await
                .is_err()
        );
    }
    let e = Engine::open(config.clone().with_index(Exact))
        .await
        .unwrap();
    let a = e.owner();
    let r = e.revise(&a, &x, cmd("4", "up")).await.unwrap();
    e.forget(&a, &y).await.unwrap();
    e.stage_index(&a, "A", &model, 8).await.unwrap();
    e.activate_index(&a, "A", &model.space()).await.unwrap();
    drop(e);
    for c in [config.clone().with_index(Exact), config] {
        let e = Engine::open(c).await.unwrap();
        let a = e.owner();
        let page = e.semantic_search(&a, "A", &model, "up", 4).await.unwrap();
        assert_eq!(page.hits.len(), 1);
        assert_eq!(page.hits[0].reference, r.reference);
    }
}
// Hold only the off-thread candidate builder, not HexMem's storage gate. This
// makes an index publication land exactly between snapshot and revalidation.
struct DuringBuild {
    began: std::sync::Mutex<Option<tokio::sync::oneshot::Sender<()>>>,
    resume: std::sync::Mutex<std::sync::mpsc::Receiver<()>>,
}
impl IndexFactory for DuringBuild {
    fn build(&self, rows: Vec<Vec<f32>>) -> Result<Box<dyn CandidateIndex>> {
        if let Some(began) = self.began.lock().unwrap().take() {
            began.send(()).unwrap();
            self.resume
                .lock()
                .unwrap()
                .recv_timeout(std::time::Duration::from_secs(10))
                .unwrap();
        }
        Exact.build(rows)
    }
}

#[tokio::test]
async fn background_publication_keeps_lexical_evidence_until_the_next_query() {
    let d = tempdir().unwrap();
    let (began, started) = tokio::sync::oneshot::channel();
    let (resume, release) = std::sync::mpsc::channel();
    let barrier = DuringBuild {
        began: std::sync::Mutex::new(Some(began)),
        resume: std::sync::Mutex::new(release),
    };
    let e = Engine::open(Config::new(d.path().join("store")).with_index(barrier))
        .await
        .unwrap();
    let a = e.owner();
    let model = WordVectors::load(b"left 1 0\nright 0 1").unwrap();
    let original = e.remember(&a, cmd("1", "left")).await.unwrap();
    e.index_pending(&a, "A", &model, 1).await.unwrap();
    e.remember(&a, cmd("2", "right")).await.unwrap();
    let publish = async {
        tokio::time::timeout(std::time::Duration::from_secs(10), started)
            .await
            .unwrap()
            .unwrap();
        e.index_pending(&a, "A", &model, 1).await.unwrap();
        resume.send(()).unwrap();
    };
    let (answer, ()) = tokio::join!(
        e.contextualize(&a, "A", "left", Some(&model), None),
        publish
    );
    let packet = answer.unwrap();
    assert_eq!(
        packet.matches[0].decision.record.reference,
        original.reference
    );
    assert_eq!(packet.semantic, hexmem::Coverage::Partial);
    assert!(packet.partial);
    let next = e
        .contextualize(&a, "A", "left", Some(&model), None)
        .await
        .unwrap();
    assert_eq!(next.semantic, hexmem::Coverage::Ready);
}

struct Invalid;
impl IndexFactory for Invalid {
    fn build(&self, _: Vec<Vec<f32>>) -> Result<Box<dyn CandidateIndex>> {
        Ok(Box::new(Invalid))
    }
}
impl CandidateIndex for Invalid {
    fn search(&self, _: &[f32], _: usize) -> Result<Vec<(usize, f32)>> {
        Ok(vec![(0, 1.), (0, 1.)])
    }
}
#[tokio::test]
async fn invalid_candidate_lists_fail_closed_without_losing_direct_access() {
    let d = tempdir().unwrap();
    let e = Engine::open(Config::new(d.path().join("d")).with_index(Invalid))
        .await
        .unwrap();
    let a = e.owner();
    let model = WordVectors::load(b"left 1 0\nright 0 1").unwrap();
    let t = e.remember(&a, cmd("1", "left")).await.unwrap();
    e.remember(&a, cmd("2", "right")).await.unwrap();
    e.index_pending(&a, "A", &model, 8).await.unwrap();
    assert!(matches!(
        e.semantic_search(&a, "A", &model, "left", 4).await,
        Err(Error::Integrity)
    ));
    assert!(e.explain(&a, &t.reference).await.is_ok());
}
