use hexmem::metrics::{Manifest, Question, Sample};
// Unit-test arithmetic only: explicit toy values, never emitted as a measured run.
pub fn fixture() -> (Manifest, Vec<Question>, Vec<Sample>) {
    let questions: Vec<Question> = include_str!("../../fixtures/questions.jsonl")
        .lines()
        .map(|s| serde_json::from_str(s).unwrap())
        .collect();
    let m = Manifest {
        machine: "unit fixture".into(),
        revision: "0".repeat(40),
        model: "fixture".into(),
        repetitions: 1,
        concurrency: 1,
        partitions: vec!["p".into()],
        questions_sha256: String::new(),
        records: 9,
        source_bytes: 10,
        edges: 1,
        vectors: 1,
        resident_bytes: 1,
        index_bytes: 1,
        rebuild_ns: 1,
    };
    let mut samples = vec![];
    for q in &questions {
        for lane in ["index", "authorized", "plugin", "packet"] {
            samples.push(Sample {
                id: q.id.clone(),
                lane: lane.into(),
                repetition: 0,
                workload: "hot".into(),
                partition: "p".into(),
                elapsed_ns: 400,
                first_record_ns: (!q.relevant.is_empty()).then_some(100),
                hit: !q.relevant.is_empty(),
                lag_ns: 11,
                returned: q.relevant.clone(),
                citations: q.citations.clone(),
                disputed: q.disputed,
                source_errors: 0,
            });
        }
    }
    (m, questions, samples)
}
