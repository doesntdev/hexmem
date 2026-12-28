//! Opt-in, synthetic retrieval guard. The independently labeled Blink/MCP
//! workload is separate: these wide, orthogonal vectors exercise paging.
use hexmem::{
    Command, Config, Coverage, Embedding, Engine, Error, Ref, Result, Rights, Space,
    sql::{Database, Provider, Session, SqlFuture, Stream, Turso, Value},
};
use std::{
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Instant,
};

// Count real queries, not EXPLAIN output or a particular spelling of the SQL.
#[derive(Clone, Default)]
struct Counter(Arc<AtomicUsize>);
struct Store(Box<dyn Database>, Counter);
struct Reader(Box<dyn Session>, Counter);
impl Provider for Counter {
    fn open<'a>(&'a self, path: &'a Path) -> SqlFuture<'a, Box<dyn Database>> {
        Box::pin(async move {
            Ok(Box::new(Store(Turso.open(path).await?, self.clone())) as Box<dyn Database>)
        })
    }
}
impl Database for Store {
    fn connect(&self) -> Result<Box<dyn Session>> {
        Ok(Box::new(Reader(self.0.connect()?, self.1.clone())))
    }
}
impl Session for Reader {
    fn execute<'a>(&'a self, sql: &'a str, args: Vec<Value>) -> SqlFuture<'a, u64> {
        self.0.execute(sql, args)
    }
    fn batch<'a>(&'a self, sql: &'a str) -> SqlFuture<'a, ()> {
        self.0.batch(sql)
    }
    fn query<'a>(&'a self, sql: &'a str, args: Vec<Value>) -> SqlFuture<'a, Box<dyn Stream>> {
        self.1.0.fetch_add(1, Ordering::Relaxed);
        self.0.query(sql, args)
    }
}

// 512 × 8192 f32s fill a 16 MiB page. Every statement has a different
// principal axis. The query has a dense offset, but its winner is unambiguous.
struct Axes;
impl Embedding for Axes {
    fn space(&self) -> Space {
        Space::cosine("fixture", "axes", "1", 8192)
    }
    fn embed(&self, input: &str) -> Result<Vec<f32>> {
        let first = input.split_whitespace().next().unwrap();
        let slot = first[4..].parse::<usize>().unwrap();
        let mut v = vec![if first.starts_with("seek") { 0.03 } else { 0.0 }; 8192];
        v[slot] += 1.0;
        Ok(v)
    }
}
fn save(i: usize) -> Command {
    let statement = format!("item{i} goes to the clerk");
    Command {
        scope: "bench".into(),
        key: format!("key{i}"),
        origin: "fixture".into(),
        source: format!("{statement}\nSource clue{i}"),
        statement,
        aliases: vec![format!("receipt{i}")],
        rationale: None,
        effective_from: None,
    }
}

async fn measure(
    e: &Engine,
    reader: &hexmem::Actor,
    refs: &[Ref],
    counter: &Counter,
) -> Result<()> {
    let n = refs.len();
    // The largest id lives on the last page regardless of UUID assignment.
    let last = (0..n).max_by_key(|&i| &refs[i].address.id).unwrap();
    let mut times = Vec::new();
    let mut first = 0;
    for j in 0..=32 {
        let i = if j <= 1 { last } else { (j * 37) % n };
        let query = format!("seek{i}");
        let start = Instant::now();
        let page = e.semantic_search(reader, "bench", &Axes, &query, 8).await?;
        let elapsed = start.elapsed();
        assert_eq!(page.hits.len(), 8);
        assert_eq!(page.hits[0].reference, refs[i]);
        assert_eq!(page.coverage, Coverage::Ready);
        if j == 0 {
            first = elapsed.as_micros();
        } else {
            times.push(elapsed.as_micros());
        }
    }
    times.sort_unstable();
    println!(
        "{n} records: first {first} µs; 32/32 warm queries ranked first; p50 {} µs, p95 {} µs",
        times[15], times[30]
    );

    // No passage or decision hits: only query width changes between samples.
    let mut counts = Vec::new();
    for width in [1, 4, 32] {
        let words = (0..width)
            .map(|i| format!("absent{i}"))
            .collect::<Vec<_>>()
            .join(" ");
        counter.0.store(0, Ordering::Relaxed);
        let start = Instant::now();
        let answer = e.contextualize(reader, "bench", &words, None, None).await?;
        let elapsed = start.elapsed();
        assert!(answer.matches.is_empty() && answer.leads.is_empty());
        let count = counter.0.load(Ordering::Relaxed);
        println!(
            "  negative lookup (width {width}): {count} SQL reads, {} µs",
            elapsed.as_micros()
        );
        counts.push(count);
    }
    assert!(
        counts.windows(2).all(|pair| pair[0] == pair[1]),
        "query count grew per term"
    );

    // Flood the first posting range, then ask for a record beyond its cap.
    let literal = e
        .search(reader, "bench", &format!("clerk item{last} receipt{last}"))
        .await?;
    assert!(literal.partial);
    assert_eq!(literal.hits[0], refs[last]);
    let sentence = format!("What is the rule for item{last} and why?");
    let answer = e
        .contextualize(reader, "bench", &sentence, None, None)
        .await?;
    assert_eq!(answer.matches.len(), 1);
    assert_eq!(answer.matches[0].decision.record.reference, refs[last]);
    assert_eq!(answer.leads.len(), 1);
    assert_eq!(answer.leads[0].citation.source, refs[last]);
    Ok(())
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let counter = Counter::default();
    let e = Engine::open(Config::new(dir.path().join("store")).with_sql(counter.clone())).await?;
    let owner = e.owner();
    let reader = e.principal("reader")?;
    e.set_grant(&owner, "bench", &reader, Rights::READ).await?;
    let mut refs = Vec::new();
    for n in [511, 512, 513] {
        while refs.len() < n {
            refs.push(e.remember(&owner, save(refs.len())).await?.reference);
        }
        while e.index_pending(&owner, "bench", &Axes, 128).await?.indexed == 128 {}
        measure(&e, &reader, &refs, &counter).await?;
    }
    // Find both a fresh objection and the exact supporting revisions. A
    // wider frontier at the same depth must not add per-document queries.
    let mut linked_reads = Vec::new();
    for (i, target) in refs[1..=16].iter().enumerate() {
        let relation = if i == 0 {
            hexmem::Relation::ContradictedBy
        } else {
            hexmem::Relation::SupportedBy
        };
        e.link(&owner, &refs[0], relation, target).await?;
        if i == 0 || i == 15 {
            counter.0.store(0, Ordering::Relaxed);
            let start = Instant::now();
            let answer = e
                .contextualize(&reader, "bench", "receipt0", None, None)
                .await?;
            let elapsed = start.elapsed();
            let hit = &answer.matches[0];
            assert!(hit.disputed);
            assert_eq!(hit.opposing[0].record.reference, refs[1]);
            assert_eq!(hit.supporting.len(), i);
            assert!(
                refs[2..2 + i]
                    .iter()
                    .all(|r| hit.supporting.iter().any(|p| &p.record.reference == r))
            );
            let count = counter.0.load(Ordering::Relaxed);
            println!(
                "  linked packet (width {}): {count} SQL reads, {} µs",
                i + 1,
                elapsed.as_micros()
            );
            linked_reads.push(count);
        }
    }
    assert_eq!(
        linked_reads[0], linked_reads[1],
        "per-related-record lookup"
    );
    e.set_grant(&owner, "bench", &reader, Rights::NONE).await?;
    assert!(matches!(
        e.semantic_search(&reader, "bench", &Axes, "seek0", 8).await,
        Err(Error::NotFound)
    ));
    Ok(())
}
