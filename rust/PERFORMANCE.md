# Retrieval performance and quality

## Local retrieval benchmark

On December 28, 2026, a warm `contextualize` call over local MCP took **2.49 ms at the median** and **3.71 ms at p95** for a full question against 10,000 synthetic decisions. The same questions on the same records previously took **35.50 seconds at the median**. This measures the request through the decoded reply, including search, evidence assembly, serialization and local transport. It excludes startup, prompt processing and LLM generation.

### Full questions with topic keywords

Example: “What is the rule for payment retry timeout and why?” Times below are in milliseconds, including misses. Counts in the last column use each of the 32 distinct questions once, not repeated calls.

| Records | Calls per build | Before p50 | Before p95 | After p50 | After p95 | After p99 | Intended decision first, before → after |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 100 | 192 | 17.89 | 22.05 | 1.36 | 1.62 | 1.88 | 32 → 32 |
| 512 | 192 | 251.39 | 261.96 | 1.47 | 1.65 | 2.07 | 31 → 32 |
| 513 | 192 | 149.79 | 160.32 | 1.48 | 1.85 | 2.01 | 20 → 32 |
| 1,000 | 192 | 473.24 | 504.63 | 1.53 | 1.92 | 2.14 | 20 → 32 |
| 10,000 | 32 | 35,502.54 | 37,413.05 | 2.49 | 3.71 | 4.41 | 22 → 32 |

The old search sometimes got faster at 513 because it stopped considering many eligible records. The new default scores every eligible vector in bounded pages. It also seeks current revisions by scope and ID, filters common filler words from the keyword part of a question, and batches lookups without letting one common word consume another word’s allowance. In a separate trace of the payment question at 1,000 records, SQL reads fell from 111 to 22. The two word indexes took two statements instead of 20, still with a separate bounded seek per retained term. Literal `search` is unchanged.

### Paraphrases without shared keywords

For each query, did the intended revision appear in the first eight decisions? These 32 phrases had **zero literal hits** in the statements or aliases. The reference column ranks all eligible statements by cosine similarity using the same Blink encoder, independently of the retrieval index.

| Records | Before | After | Exhaustive cosine |
| ---: | ---: | ---: | ---: |
| 100 | 30/32 | 30/32 | 30/32 |
| 512 | 30/32 | 30/32 | 30/32 |
| 513 | 6/32 | 30/32 | 30/32 |
| 1,000 | 6/32 | 26/32 | 26/32 |
| 10,000 | 5/32 | 25/32 | 25/32 |

At each size the engine’s semantic top eight matched the reference in all 256 positions, including order. **Agreement with the encoder is not agreement with the user.** At 10,000 records, “video captions” put the lecture-subtitle decision first, but “avoid double billing” put the payment decision 86th in the reference ranking. Using the full question with payment keywords brought it to first place. The [three-note demo](https://doesntdev.github.io/hexmem/#demo) has a different query and far fewer competing records.

All 12 unrelated queries at 10,000 records returned eight suggestions each, despite having no keyword or source hits. Check the statement and its source before using it. An MCP connection does not automatically inject suggestions into prompts. `semantic: ready` describes vector coverage, not relevance or completeness of the returned packet. All 32 updated full-question replies at 10,000 had `partial: true`: the packet can include at most eight decisions and four source leads.

### Timing boundaries at 10,000 records

These are separate measurements, not parts to add together. All times are in milliseconds. The first two rows use the same direct MCP run as the comparison above.

| Operation | Calls | Median | p95 |
| --- | ---: | ---: | ---: |
| Random ID lookup | 32 | 0.172 | 0.288 |
| Short topic, then `inspect` the first citation | 32 | 2.199 | 3.728 |
| Full question on freshly indexed records with new IDs | 32 | 2.22 | 3.69 |
| Full question across six direct MCP runs, including the paired run | 192 | 2.16 | 3.55 |
| Full question through a second client using native Hermes dispatch | 128 | 2.77 | 4.25 |
| New server process through first short-topic result | 5 | 144.34 | 253.08 |

New-process time includes launch, model load and discovery on an already indexed store. Median process RSS after the first result rose from 56.8 to 64.6 MiB. The OS page cache was not flushed. The Hermes run used an isolated synthetic profile and MCP SDK 2.3.0, not a live agent conversation.

### Method and data

- **Builds:** [before](https://github.com/doesntdev/hexmem/commit/aa30db5ac65e488f76a6322ab3f9d778c4e2db50) (same executable sources as [the documentation baseline](https://github.com/doesntdev/hexmem/commit/699d43f5efe168e91a2eddfea3260cf601e171fc)) and [after](https://github.com/doesntdev/hexmem/commit/364d7b51bb314a1dac798b8962e0891e66aff9be), both `3.0.0-dev.2`. Release builds, Rust 1.98.1, Turso 0.8.4, [Blink-8M INT8](models/blink-8M-int8/NOTICE.txt), 256 dimensions, CPU only. AMD Ryzen 9 7900X, Linux x86-64.
- **Workload:** one scope, short fictional decisions with one revision and one cited reason each, no graph edges. The 10,000-record fixture had 1,124,242 source bytes and 10,240,000 vector bytes. The vectors fit in one resident page. Work grows with the number of eligible vectors; these numbers do not predict cold-disk, highly linked, concurrent production or terabyte-scale latency.
- **Pairing:** the earlier executable ran first, then the updated one, on the same stored IDs and query order. Desktop activity continued; some baseline work overlapped other build and fixture jobs. Do not treat the difference as a universal speedup. Exclude warm-up; take nearest-rank percentiles, with p99 equal to the maximum for 32 calls. Repetitions reuse the same labels.
- **Check the numbers:** [fictional cases](benches/results/2026-12-28/cases.csv), [paired question timings](benches/results/2026-12-28/questions.csv), [paraphrase ranks](benches/results/2026-12-28/paraphrases.csv) and [unrelated queries](benches/results/2026-12-28/unrelated.csv). Join the two paired files to the fictional cases by `case`. The unrelated queries are a separate control. For each size, sort a timing column in nanoseconds and take the one-based row `ceil(percentile × count / 100)`. Divide by 1,000,000 for milliseconds. For quality, use block 1 only (already selected for paraphrases). Rank 0 means absent from the returned decisions. `cosine_rank` is the position in the full reference ranking; `ordered_top8` is 1 when all eight semantic neighbors matched in order.

The following regression benchmark exercises different inputs. It does **not** reproduce the language measurements above.

## Retrieval regression benchmark

From `rust/`, run `cargo bench --locked --bench retrieval`. This opt-in benchmark creates and removes a private local fixture. It does not access an agent profile or start an inference service. The deterministic vectors are **not** a Blink quality benchmark. They are wide enough that adding the 513th row forces a second page. Both the old routing cutoff and the new page boundary must leave the best candidate reachable, including the last ID in sort order.

- The timer covers `Engine::semantic_search` for an authorized reader. The first call after population or a write is separate from the 32 subsequent calls. The benchmark checks the expected winner and coverage, then prints median and p95 timings. It also counts SQL reads at one, four and 32 distinct search terms and compares equally deep graphs with one and 16 links. It fails if reads grow per word or per linked document, or if the returned evidence fails the fixture checks. Absolute timings are machine-dependent.
- For actual language quality, compare top-eight revision IDs against exhaustive cosine for the same encoder, scope, eligible population and query. Score the intended decision separately. Vary the corpus at 512 and 513, check larger sizes, include queries with no shared words and cases with no relevant decision at all. A positive cosine is not an instruction to inject context. Report `semantic` index coverage separately from the `partial` packet flag.
- A default query scores all eligible projections, including recent changes. The owner keeps at most the first page of one scope and generation: at most 16,384 rows or 16 MiB of raw f32 vectors, whichever comes first. This is **not** an RSS limit. Metadata, index overhead, the encoder and transient rebuilds or later pages consume additional memory. Larger scopes stream the remaining pages by ID on each call. Time grows with the eligible population; the page budget never silently truncates recall.
- An edit to a complete resident page can refresh only affected windows and partial tails. Expiry, switching scopes, replacing a generation, losing a page boundary, a large change set or trimming the cache can require a fresh read. Authorization, the active generation, the write epoch, expiration and current revision eligibility are checked before serving vector hits. Measure a new owner and the first read after writes, not only repeated warm queries.

## Inputs and interpretation

`measure` is a separate **offline evidence verifier**. It reads observations from a separately authorized workload driver. It does not time a demo, launch a load generator, infer the hardware or fill gaps. The CSV extracts above are not a `measure` input suite. Never present unit-test accounting values as measurements.

The proposed fast-path target is warm **authorized** D1 p95 below 100 μs for a small current record. Measure entry through permission, freshness and return. Time an index-only lookup, the complete CLI/MCP tool boundary, and a cited context packet separately. Redact actual prompts, identities, source text and tokens from observations. Report first-correct-record and complete-packet time separately. A warm subset does not establish latency across a cold corpus.

Use a private evidence directory. After authorizing data and hardware, the report command is `cargo run --release --locked --bin measure -- --suite mixed --corpus "$HEXMEM_CORPUS"`. Supply the following files:

- `questions.jsonl`: one independent judgment per item; see `fixtures/questions.jsonl` for the shape and mandatory classes. Each id is unique. `eligible` is the exact set of allowed revision handles, `relevant` the labeled top-k reference, `citations` the required allowable passage handles. Generate labels independently from original bytes and authorization, not from the system under evaluation. For vector evaluation, compute exact cosine over all eligible normalized rows; the exact test adapter compares backend contract behavior only within the candidate window. Freeze the labels before tuning. The shipped labels illustrate schema, not measured evidence.
- `manifest.json`: one JSON object matching `metrics::Manifest`. Include machine and storage description, exact Git revision, immutable model identity, concurrency, repetitions, SHA-256 of the raw question file, records/vectors/edges, active partition IDs, logical source bytes, measured index bytes, resident bytes and rebuild nanoseconds.
- `samples.jsonl`: exactly one `metrics::Sample` per question, repetition (zero-based) and lane (`index`, `authorized`, `plugin`, `packet`). Include the active partition, workload class, end-to-end nanoseconds, time to first correct record or null on a miss, hit flag, index lag, returned revision handles, actual verified citation handles, dispute status and source error count. Keep original evidence and failures separately. Hashes bind input bytes, not the honesty of the driver.

The report uses nearest-rank percentiles by lane and workload, aggregate label precision and recall, citation/contradiction checks, authorized hit rate and indexing lag. It fails closed for missing observations, duplicate identifiers, foreign or withdrawn hits, invented citations, missed disputes or source errors. A passing report checks the supplied evidence; it is not independent attestation of a collector, CPU cache state or an endpoint. Compare against the same workload, labels and hardware, reporting regressions as well as gains.

## Scale admission

`--suite scale` additionally requires actual UTF-8 payloads under `sources/<partition>/<lowercase SHA-256 of original bytes>` in the evidence directory. Each file denotes a record in the declared inventory. Partition names are alphanumeric, hyphens or underscores. Use authorized, redacted copies; no symlinks. Supply `cold`, `hot`, `skewed`, `updates` and `restart` observations in every lane. A cold result must be present in each partition. Include random cold selection across the address space and concentrated hot-project traffic. A few labels or a fast replay cannot establish workload representativeness.

`records` counts files. `source_bytes` is the sum of distinct, nonblank source blocks (64 KiB aligned from each source's beginning, SHA-256 deduplicated across partitions, outer whitespace and NUL padding excluded). This definition intentionally undercounts repeated blocks. The verifier rejects incomplete classes, empty or missing partitions, wrong content digests, mismatched totals and fewer than 10¹² distinct bytes. It streams files one at a time but needs memory for the set of distinct block digests and observations. The verifier cannot establish non-duplication after arbitrary transformations, independently attest the origin of a trace or prove a deployment's scale. The operator must retain the collector, partition mapping and raw evidence for review. No scale run has been performed.
