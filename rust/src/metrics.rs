//! Offline measurement accounting. Reject incomplete samples instead of hiding failures.
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};

pub type Check<T> = Result<T, &'static str>;
const LANES: [&str; 4] = ["index", "authorized", "plugin", "packet"];
const CLASSES: [&str; 9] = [
    "known",
    "unknown",
    "paraphrase",
    "rare_entity",
    "high_degree",
    "revoked",
    "dispute",
    "cold_miss",
    "withdrawn",
];

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub machine: String,
    pub revision: String,
    pub model: String,
    pub concurrency: usize,
    pub repetitions: usize,
    pub questions_sha256: String,
    pub records: u64,
    pub vectors: u64,
    pub edges: u64,
    pub source_bytes: u64,
    pub resident_bytes: u64,
    pub index_bytes: u64,
    pub rebuild_ns: u64,
    pub partitions: Vec<String>,
}
#[derive(Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct Question {
    pub id: String,
    pub kind: String,
    pub question: String,
    pub eligible: Vec<String>,
    pub relevant: Vec<String>,
    pub citations: Vec<String>,
    pub disputed: bool,
}
#[derive(Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct Sample {
    pub id: String,
    pub repetition: usize,
    pub lane: String,
    pub workload: String,
    pub partition: String,
    pub elapsed_ns: u64,
    pub first_record_ns: Option<u64>,
    pub hit: bool,
    pub lag_ns: u64,
    pub returned: Vec<String>,
    pub citations: Vec<String>,
    pub disputed: bool,
    pub source_errors: u64,
}
fn lines<T: serde::de::DeserializeOwned>(bytes: &[u8]) -> Check<Vec<T>> {
    std::str::from_utf8(bytes)
        .map_err(|_| "invalid UTF-8")?
        .lines()
        .map(|s| serde_json::from_str(s).map_err(|_| "invalid evidence row"))
        .collect()
}
fn quantiles(mut samples: Vec<u64>) -> Value {
    if samples.is_empty() {
        return Value::Null;
    }
    samples.sort_unstable();
    let n = samples.len();
    let q = |pct: usize| samples[(pct * n).div_ceil(100) - 1];
    json!({"n":n,"p50":q(50),"p95":q(95),"p99":q(99)})
}

/// Compare observed identifiers against independent, revision-pinned relevance and access labels.
pub fn evaluate(m: &Manifest, questions: &[Question], samples: &[Sample]) -> Check<Value> {
    if m.repetitions == 0
        || m.concurrency == 0
        || m.machine.trim().is_empty()
        || m.revision.len() != 40
        || !m.revision.bytes().all(|b| b.is_ascii_hexdigit())
        || m.model.trim().is_empty()
        || m.partitions.is_empty()
        || m.records == 0
        || m.resident_bytes == 0
    {
        return Err("incomplete workload manifest");
    }
    let labels = questions
        .iter()
        .map(|q| (q.id.as_str(), q))
        .collect::<BTreeMap<_, _>>();
    if labels.len() != questions.len()
        || CLASSES
            .iter()
            .any(|kind| !questions.iter().any(|q| q.kind == *kind))
    {
        return Err("missing or duplicate labels");
    }
    for q in questions {
        let negative = matches!(q.kind.as_str(), "revoked" | "withdrawn" | "cold_miss");
        if q.id.trim().is_empty()
            || q.question.trim().is_empty()
            || !CLASSES.contains(&q.kind.as_str())
            || q.relevant.iter().any(|v| !q.eligible.contains(v))
            || q.relevant.iter().collect::<BTreeSet<_>>().len() != q.relevant.len()
            || negative != q.relevant.is_empty()
            || (negative && (!q.eligible.is_empty() || !q.citations.is_empty()))
            || (q.kind == "unknown" && !q.citations.is_empty())
            || (q.kind == "known" && q.citations.is_empty())
            || (q.kind == "dispute" && !q.disputed)
        {
            return Err("inconsistent ground truth");
        }
    }
    let expected = questions
        .len()
        .checked_mul(m.repetitions)
        .and_then(|n| n.checked_mul(LANES.len()))
        .ok_or("invalid sample count")?;
    if expected != samples.len() {
        return Err("missing or extra samples");
    }
    let mut seen = BTreeSet::new();
    let mut times = BTreeMap::<String, Vec<u64>>::new();
    let mut first = vec![];
    let mut lag = vec![];
    let (mut matched, mut relevant, mut returned, mut citations, mut hits) =
        (0usize, 0usize, 0usize, 0usize, 0usize);
    for s in samples {
        let q = labels.get(s.id.as_str()).ok_or("unlabeled sample")?;
        if !LANES.contains(&s.lane.as_str())
            || s.repetition >= m.repetitions
            || !seen.insert((&s.id, s.repetition, &s.lane))
            || !m.partitions.contains(&s.partition)
            || s.workload.trim().is_empty()
        {
            return Err("invalid or duplicate sample");
        }
        if s.source_errors != 0
            || s.elapsed_ns == 0
            || s.first_record_ns.is_some_and(|t| t > s.elapsed_ns)
        {
            return Err("source error or invalid clock");
        }
        if s.returned.is_empty() && (s.hit || !s.citations.is_empty() || s.disputed) {
            return Err("empty result cannot count as a hit");
        }
        if s.citations.iter().collect::<BTreeSet<_>>().len() != s.citations.len() {
            return Err("duplicate citation");
        }
        if s.returned.iter().any(|id| !q.eligible.contains(id))
            || s.returned.iter().collect::<BTreeSet<_>>().len() != s.returned.len()
        {
            return Err("ineligible or duplicate result");
        }
        if s.citations.iter().any(|id| !q.citations.contains(id)) {
            return Err("invented or unauthorized citation");
        }
        if s.lane == "packet" {
            if s.disputed != q.disputed || q.citations.iter().any(|id| !s.citations.contains(id)) {
                return Err("missing citation or incorrect dispute");
            }
            if s.first_record_ns.is_some() == s.returned.is_empty()
                || (s.returned.is_empty() && !q.relevant.is_empty())
            {
                return Err("invalid first-record accounting");
            }
            if let Some(t) = s.first_record_ns {
                first.push(t)
            }
            matched += s
                .returned
                .iter()
                .filter(|id| q.relevant.contains(id))
                .count();
            relevant += q.relevant.len();
            returned += s.returned.len();
            citations += s.citations.len();
        }
        if s.lane == "authorized" && s.hit {
            hits += 1;
        }
        lag.push(s.lag_ns);
        times
            .entry(format!("{}:{}", s.lane, s.workload))
            .or_default()
            .push(s.elapsed_ns);
    }
    let distributions = times
        .into_iter()
        .map(|(k, v)| (k, quantiles(v)))
        .collect::<BTreeMap<_, _>>();
    Ok(
        json!({"manifest":m,"samples":seen.len(),"latency_ns":distributions,"time_to_first_record_ns":quantiles(first),"index_lag_ns":quantiles(lag),"quality":{"precision":matched as f64/returned.max(1) as f64,"recall":matched as f64/relevant.max(1) as f64,"matched":matched,"gold":relevant,"retrieved":returned,"citations_checked":citations,"missed_disputes":0,"unauthorized_returns":0,"source_errors":0},"authorized_hit_rate":hits as f64/(questions.len()*m.repetitions) as f64}),
    )
}

pub fn report(dir: &Path, suite: &str) -> Check<Value> {
    let m: Manifest = serde_json::from_slice(
        &fs::read(dir.join("manifest.json")).map_err(|_| "missing manifest")?,
    )
    .map_err(|_| "invalid manifest")?;
    let labels = fs::read(dir.join("questions.jsonl")).map_err(|_| "missing labels")?;
    if crate::store::digest(&labels) != m.questions_sha256 {
        return Err("labels differ from manifest");
    }
    let questions = lines::<Question>(&labels)?;
    let samples =
        lines::<Sample>(&fs::read(dir.join("samples.jsonl")).map_err(|_| "missing samples")?)?;
    let mut result = evaluate(&m, &questions, &samples)?;
    if suite != "mixed" {
        return Err("unknown suite");
    }
    result["suite"] = json!(suite);
    Ok(result)
}
