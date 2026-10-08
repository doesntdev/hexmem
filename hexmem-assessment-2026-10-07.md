# HexMem assessment — 2026-10-07

## Executive verdict

**Keep the product thesis and the PostgreSQL/pgvector + TypeScript foundation. Do not treat the current release as a secure multi-agent memory service. Stabilize it before adding more intelligence or integrations.**

There is a real implementation here, not just a skeleton: agent registration, core memory, session messages, structured records, keyword recall, relationship edges, an SDK, and an OpenClaw adapter. Source compilation succeeds, all eleven migrations apply to a fresh PostgreSQL database, and most existing API tests pass without an inference provider.

The serious weaknesses are correctness and trust boundaries:

- A real agent-scoped **read-only** key can read, create, modify, and delete another agent's records.
- An agent-scoped writer can mint an unscoped admin credential.
- The documented production start command and Dockerfile fail. Fixing the start path alone exposes a second migration-path failure.
- OpenAI embeddings produce 1536 dimensions against a schema fixed at 768. Changing providers is also not tracked as a change of embedding space.
- Extraction and summarization are Gemini-only, hardcode `gemini-2.0-flash`, and hide failures as empty output/null summaries.
- Recall can return superseded/expired facts and archived or cross-agent graph targets. Decision/task/event recall often returns only a title.
- Decay ignores agent-specific overrides in its scheduled global sweep and can skip the cooling period entirely for session messages/events.
- Public interfaces have drifted: documented SDK slugs fail for writes, some advertised update methods have no route, plugin filters are incompatible, and its SQL tool calls a nonexistent endpoint.

**Recommendation:** a stabilization/hardening release first; then a provider-neutral, provenance-aware memory core; then measured retrieval improvements and framework integrations. This does not justify a wholesale language or database rewrite.

## Scope and repository baseline

| Item | Verified value |
|---|---|
| Repository | https://github.com/doesntdev/hexmem |
| Local checkout | `/home/logan/Documents/dev/hexmem` |
| Reviewed branch | `main` |
| Reviewed commit | `f686faeddf135bdb07b2e1e3f53661b622ca98e6` |
| Most recent source commit | 2026-02-24, “Replace ASCII architecture diagram with Mermaid” |
| Remote branches | One actual head: `main`; GitHub API and `git ls-remote --heads` agree |
| Branch protection | GitHub branch response reports `protected: false` |
| GitHub releases / Actions runs | No releases; Actions API reports zero runs |
| Existing open issue | [#1: hardcoded extraction model](https://github.com/doesntdev/hexmem/issues/1) |
| Package version / license | `2.0.0` / `AGPL-3.0-only` |
| Tracked files | 59 |
| TypeScript | 37 files; 6,152 lines including tests; 5,097 non-test lines |
| SQL migrations | Eleven files |

Counts describe size, not quality. There are no tracked GitHub workflows. The existing workspace graph was queried first but did not surface useful HexMem context; this new clone was assessed directly without rebuilding the workspace graph.

An independent source-only reviewer examined the same pinned commit. Its material findings were reconciled against the unchanged checkout and incorporated below. This corroborates source analysis; it is not additional cloud-provider or full OpenClaw runtime acceptance.

### Safety and evidence levels

- **Live reproduction:** real application/API, SDK, or plugin handler against disposable PostgreSQL/pgvector.
- **Query/shape reproduction:** a targeted local database test establishes a SQL or dimension contract; it does not prove model output or quality.
- **Source-backed:** defect is established by inspected control flow/interface declarations, but that exact behavior was not exercised end-to-end.
- **Not established:** cloud-provider availability/quality, current full OpenClaw runtime compatibility, representative-scale performance, production deployments, or backup/restore acceptance.

No production database, live agent profile, or cloud inference credential was used. The database ran with ephemeral storage in an isolated `--network none` namespace; the API/test container joined that namespace, so the tests' hardcoded localhost port could not reach another local service or the LAN. Public development authentication fixtures were used only inside that isolated namespace. Regular scoped credentials were generated for authorization probes; their values are not recorded here.

Tracked source and lockfile stayed unchanged. The local checkout has installed dependencies and ignored compiled output; this assessment is the only intentional new project document. No commits, pushes, deployments, or live OpenClaw/Hermes configuration changes were made.

## Execution results

| Check | Result | Interpretation |
|---|---|---|
| `npm ci --ignore-scripts --no-audit --no-fund` | PASS; 173 packages installed | Locked dependencies installed without lifecycle scripts |
| `npm run build` | PASS, exit 0 | Strict TypeScript source + SDK compile |
| `npm start` after build | FAIL, exit 1 | `MODULE_NOT_FOUND` for `dist/server.js` |
| `node dist/src/server.js` with disposable DB | FAIL, exit 1 | Looks for nonexistent `/app/dist/migrations` |
| `podman build ... .` using supplied Dockerfile | FAIL, build exit 2 | SDK is not copied; CLI imports cannot resolve |
| Source server via repository `tsx` | PASS | DB-connected API health HTTP 200; embeddings explicitly “not configured” |
| Fresh DB migrations | PASS | All eleven named migrations recorded |
| Existing `npm test` suite | **74 passed / 4 failed / 78 total** | Four failures depend on deliberately unavailable inference providers |
| `npm audit --json` | FAIL, exit 1 | 14 flagged packages: 2 critical, 9 high, 2 moderate, 1 low |
| `npm audit --omit=dev --json` | FAIL, exit 1 | Four high-severity production dependency findings; zero production criticals |
| `npm pack --dry-run --json` | Completes | Source/tests/plugin shipped; compiled `dist` is excluded; published CLI contract needs repair |
| CLI entry under Node 20.20.2 | FAIL, exit 1 | `ERR_UNKNOWN_FILE_EXTENSION` for `src/cli.ts` |
| Targeted probes | 28 recorded observations | Includes controls and a non-reproducing naive race attempt, not 28 unique defects |

### Existing tests by file

| Test file | Passed | Failed | Total |
|---|---:|---:|---:|
| `phase1-foundation.test.ts` | 12 | 0 | 12 |
| `phase2-sessions.test.ts` | 5 | 3 | 8 |
| `phase3-structured.test.ts` | 19 | 0 | 19 |
| `phase4-recall.test.ts` | 11 | 0 | 11 |
| `phase5-sdk.test.ts` | 27 | 1 | 28 |

The failures were: extraction returned zero items; session summary was null; API semantic search returned 503; SDK semantic search received that 503. These are **not a claim that paid-provider operation is broken**: no provider was configured. They show that the default suite cannot run fully offline and that it does not isolate provider contracts from HTTP/database behavior.

The passing foundation tests use the broad development bypass and do not test scoped permissions. A positive control during this assessment did confirm that a read-only key receives 403 for key revocation; the problem is not a blanket absence of authentication but inconsistent authorization across operations.

## Prioritized findings

### F01 — Critical: authentication exists, effective agent/operation authorization does not

**Evidence:** `src/services/auth.ts:85-89,129-136` returns and attaches `agentId` and permissions; normal handlers do not use them. Examples: `src/routes/agents.ts:45-64,123-148`, `src/routes/memory.ts:14-31,34-59,78-82`, and `src/routes/sessions.ts:11-35,80-100`. Agent filters on lists are caller-supplied and optional. No database RLS policies were present; this is defense-in-depth evidence, not the sole reason for the finding.

**Live results with a key scoped to agent A and permissions `['read']`:**

- GET agent B's fact: HTTP 200, correct B content returned.
- List facts without an agent filter: HTTP 200, includes B's record.
- POST a fact for B: HTTP 201; admin readback confirms it persisted under B.
- DELETE that B fact: HTTP 204; readback returns 404.
- PATCH B's core memory: HTTP 200; readback confirms the mutation.

**Impact:** agent separation is nominal. A leaked or compromised limited key gives broad memory disclosure and tampering capabilities. This blocks safe deployment across untrusted agents/users.

**Fix direction:** derive scope from authenticated identity; require operation permissions centrally; prohibit omitted/widened scope; authorize every ID lookup/update/delete and every child relation. Keep global administration explicit. Add a two-agent authorization test matrix and optional RLS defense in depth with a non-superuser runtime role.

### F02 — Critical: scoped writers can escalate to global administrator credentials

**Evidence:** `src/routes/keys.ts:20-31` accepts `write` as sufficient to create keys, then forwards caller-controlled scope and permission arrays without a maximum-permissions rule. Omitted `agent_id` becomes global in `src/services/auth.ts:49-51`. Key listing is unscoped (`src/routes/keys.ts:43-51`), and writers can revoke arbitrary key IDs (`:55-65`).

**Live result:** a writer scoped to agent A created a credential with `['read','write','admin']` and no agent ID: HTTP 201. Metadata readback confirmed `agent_id: null` and the requested admin permissions. A read-only credential could read the full metadata listing.

**Fix direction:** admin-only key administration by default; if delegated issuance is needed, enforce same/narrower scope, no privilege amplification, restricted expiration/rate policies, and ownership-controlled listing/revocation. Provide an explicit initial-admin bootstrap instead of relying on a shared dev bypass.

### F03 — High: production build/start/package paths are inconsistent

**Evidence and reproduced failures:**

1. `tsconfig.json:9-10` preserves the `src/` directory below `dist/`; `package.json:15` and `Dockerfile:22` target `dist/server.js`. Actual compiled server: `dist/src/server.js`.
2. Correcting only the invoked filename leaves `src/db/migrate.ts:6-7` resolving migrations under `dist/migrations`, while runtime packaging copies them to the project root (`Dockerfile:16`). Compiled startup reproduced `ENOENT: scandir '/app/dist/migrations'`.
3. `Dockerfile:6-8` copies `src/` but not `sdk/`; `src/cli.ts:17,281` imports the SDK. The supplied Dockerfile fails compilation with TS2307 and downstream type errors.
4. `package.json:10-11` binds the executable to TypeScript with a Node shebang (`src/cli.ts:1`). Node 20 rejects it. `npm pack --dry-run` excludes compiled output through `.gitignore` and does not provide a clean exported SDK package contract.

**Fix direction:** choose one emitted layout; split application bootstrap from importing modules; resolve/copy migrations explicitly; copy every build input; package compiled CLI/SDK with `exports`, declarations, and a `files` allowlist. Smoke-test the installed tarball and image, not just `tsc`.

### F04 — High: migration transactions are not pinned to a connection

**Evidence:** `src/db/migrate.ts:41-48` uses separate `query('BEGIN')`, SQL, bookkeeping, COMMIT/ROLLBACK calls. The helper is `getPool().query(...)` (`src/db/connection.ts:25-29`), not a checked-out transaction client. There is also no cross-process migration lock/checksum validation.

**Controlled local reproduction:** BEGIN ran on backend PID 88. A concurrent checkout occupied that connection; the following application-helper query ran on PID 89. A created probe table survived ROLLBACK. This proves the abstraction cannot guarantee atomicity under concurrency; it does not claim the clean first startup failed.

**Fix direction:** acquire one pool client for the complete transaction, always release it, add an advisory migration lock and immutable checksums, and separate privileged migration execution from the restricted runtime role.

### F05 — High: model/provider configuration is not a durable memory contract

**Evidence:** extraction and summaries hardcode `gemini-2.0-flash` (`src/services/extraction.ts:4,103-109`; `src/services/summarizer.ts:5,20-36`), even with Ollama/OpenAI selected for embeddings. The existing issue #1 already flags the extraction model; its suggested change does not address summarization or provider-neutral inference.

OpenAI returns a model configured at 1536 dimensions (`src/services/embedding/openai.ts:4-5,18-22`), while all storage is 768 (`migrations/003_sessions.sql:24`, `004_structured_memory.sql:40,68,94,117`, `010_projects_columns.sql:4`). Ollama reports 768 regardless of configured model (`src/services/embedding/ollama.ts:13-18`). Stored vectors have no provider/model/embedding-space version metadata.

**Shape reproduction:** PostgreSQL rejected a synthetic 1536-element vector for `vector(768)` with `expected 768 dimensions, not 1536` (SQLSTATE 22000). No OpenAI call was made.

**Impact:** the advertised alternative provider is structurally incompatible; same-dimension provider/model switches can silently mix incomparable vectors. Failed embeddings are often swallowed as null (`src/routes/memory.ts:370-377`), so successful storage is not equivalent to semantic-search readiness.

**Update correctness (source-backed):** task/project description-only edits do not re-embed, while title/name-only edits omit the existing description when generating the new vector (`src/routes/memory.ts:188-197,315-324`). A fact content edit whose embedding fails keeps the old vector via `COALESCE` (`:65-72`). The stored content and the vector can therefore describe different records. These paths were verified in source, not through a live embedding provider.

**Fix direction:** independent embedding/extraction/summary provider configuration; configurable model and base URL; startup dimension validation; versioned embedding-space identities; embed the complete resulting record after updates and invalidate stale vectors; explicit failed/pending/ready states; bounded retry/timeout policies; safe resumable re-embedding. Use provider-neutral local/OAuth-compatible paths where available rather than making paid Gemini mandatory.

### F06 — High: ingestion and derived memory lack recovery, validation, and atomic idempotency

**Evidence:** `src/routes/sessions.ts:130-167` awaits message embedding, inserts the message, then awaits extraction and sequential derived-item/edge inserts (`:251-355`). This is inline, not a background pipeline, despite README claims. Model output validation checks only array presence (`src/services/extraction.ts:125-137`), not each item's fields/enums/ranges. Failure becomes indistinguishable empty extraction. The extraction path does not call `checkDuplicate`; it repeatedly considers the preceding four messages (`:145-151`). There is no message idempotency key, durable work record, or whole-derived-batch transaction.

Manual dedup is a separate read then insert (`src/routes/memory.ts:21-29`), with no database uniqueness for duplicate content.

**Controlled live race:** an ordinary six-request attempt created one fact and rejected five with 409; that attempt did **not** demonstrate a race. A disposable PostgreSQL SHARE lock then synchronized two requests after duplicate checks but before inserts. Both returned 201 and two identical facts persisted. The finding is grounded in this controlled overlap, not speculation from concurrent calls alone.

**Live lifecycle result:** a session was ended successfully, then accepted another message with HTTP 201; readback confirmed it persisted. Ingestion verifies existence but not closure (`src/routes/sessions.ts:118-128`).

**Summary recovery (source-backed):** a missing/failed summary returns null, but the end route still sets `ended_at`; subsequent end requests are rejected (`src/services/summarizer.ts:20-23,57-59`; `src/routes/sessions.ts:213-225`). There is no explicit summary retry/revision endpoint or persisted failed-processing state. A nominally successful session close can leave continuity permanently incomplete through the normal API.

**Fix direction:** atomically persist source messages plus durable outbox jobs; use idempotency keys/source-message IDs; lease workers and checkpoint outcomes; validate structured generation against shared schemas; commit each derived batch atomically; apply one dedup/upsert policy to manual and extracted items; enforce session state transitions. Preserve source evidence and failure status instead of claiming successful “nothing found.”

### F07 — High: recall violates ownership and memory validity

**Evidence:** primary recall filters by caller-provided agent and `decay_status`, but does not respect `valid_until` or `superseded_by` (`src/routes/recall.ts:81-89,115-124`; validity columns: `migrations/004_structured_memory.sql:64-67`). Edge creation checks neither existence nor endpoint ownership (`src/routes/edges.ts:22-30`; polymorphic IDs have no endpoint foreign keys in `migrations/005_edges.sql:7-10`). Graph expansion scopes the edge but looks up its target by ID alone (`src/routes/recall.ts:202-227`).

**Live results:**

- A cross-agent fact edge was accepted and read back.
- Agent A's recall included B's fact under `related`.
- After B's fact was archived, the related lookup still returned it.
- A fact marked both expired and superseded was still returned by primary recall.

**Fix direction:** authorize and validate both edge endpoints; filter related reads by scope and lifecycle; consistently apply temporal validity and supersession rules. Return provenance, content, uncertainty, and supersession relationships so downstream agents can distinguish historical evidence from current truth.

### F08 — High: scheduled decay contradicts per-agent policy and cooling semantics

**Evidence:** `startBackgroundJobs()` calls `runDecaySweep()` without an agent (`src/services/jobs.ts:35-44`). Policy selection in `src/services/decay.ts:54-61` therefore chooses global defaults, but updates all agents. `access_boost` is selected but never used. Cooling-to-archive age is computed from content update/creation timestamps rather than a transition timestamp (`:84-94`). Events and session messages use their original occurrence/creation time (`:22-27`).

**Live results:**

- An agent-specific “never decay facts” policy (`ttl_days: null`) did not stop the global sweep cooling a 120-day-old fact.
- A 70-day-old session message went from active straight to archived in one sweep, rather than spending 30 days cooling.
- An old fact stayed active with `access_boost: false` because its lifetime access count exceeded the threshold.

**Fix direction:** resolve effective policy per agent/type during global maintenance; track `cooled_at`/`archived_at`; implement access-boost semantics explicitly; make pinned/protected memories separate from lifetime popularity; add lifecycle and policy-override tests.

### F09 — Medium/high: recall quality and scaling are unmeasured and weaker than the API implies

**Source evidence:** `RECALL_TABLES` projects only `title` for decisions/tasks/events (`src/routes/recall.ts:31-36`); results contain empty metadata (`:98-103,132-137`). This loses the actual choice, rationale, description, and provenance. Graph data is fetched only after reranking, so graph signals do not influence primary result order (`:154-173`). Request weights/limit are not schema-validated or bounded. Missing semantic signals retain the same weights rather than exposing effective degraded scoring (`:56-65,154-161`).

Automatic provenance edges point to `session` nodes (`src/routes/sessions.ts:270-275,298-302`), but the related-item resolver uses `RECALL_TABLES`, which supports neither sessions nor projects and skips those edges (`src/routes/recall.ts:31-37,220-222`). Thus even valid automatic provenance does not reach the consumer through related recall. Source-message IDs/spans and full typed hydration are needed, not just more graph edges.

**Database inventory:** zero HNSW/IVFFlat indexes. The migrations add trigram indexes but the query predicates use `similarity(...) > ...`; representative EXPLAIN/performance tests are needed before assuming those GIN indexes help. Searches and graph target fetches run repeated sequential queries. No production-size latency/quality claim is justified from the small fixture database.

**Fix direction:** canonical full-content projections, correct source metadata, bounded input/fan-out, observable degraded mode, evaluated fusion/reranking, indexed retrieval and batched graph fetches. Add a labeled memory corpus and relevance/latency evaluation before adding “smarter” retrieval complexity.

### F10 — Medium/high: SDK and OpenClaw contracts have drifted from the server

**Live SDK results:** SDK configuration documents ID/slug (`sdk/types.ts:10`), but store/session/list methods forward raw slugs instead of the available resolver (`sdk/client.ts:64-83,131-151,176-180`). Storing a fact with a valid documented slug produced HTTP 500. `updateDecision()` calls PUT (`:202`) but there is no corresponding server route; it returned 404 and the record stayed unchanged. `updateEvent()` has the same source-backed mismatch (`:234`; `src/routes/memory.ts:212-261`).

**Plugin handler + real API results:** `hexmem_recall` passes plural table names as `types` (`openclaw-plugin/index.ts:111-128`) while recall expects singular names. Direct recall found a fixture fact; the plugin with `tables: ['facts']` returned zero. The SQL tool returned 404 for `/api/v1/sql` (`:329-337`). Its search tool passes `table` (`:270-280`), which the server ignores in favor of `types` (`src/routes/search.ts:17-28,53`). The plugin manifest defaults to port 3737 while server/code/setup defaults use 3400 (`openclaw-plugin/openclaw.plugin.json:12-20`).

Both plugin surfaces advertise event types the DB rejects (`openclaw-plugin/index.ts:162-165`; `sdk/openclaw-tools.ts:62-65` vs. `migrations/004_structured_memory.sql:109-115`). Setup mutates the memory slot and prints completion even when individual agent/config/validation operations fail (`tools/setup-openclaw.ts:85-105,154-156,354-355,391-421`). Its `--check` mode still invokes recall during validation (`:344-355`), and recall increments memory access counts (`src/routes/recall.ts:175-182`); a matching result can therefore change decay behavior despite the no-changes claim. Validation does not exercise the installed plugin. Setup was inspected, not run against Logan's installation.

**Fix direction:** one canonical contract/schema; generate or verify SDK/tool types; consistent slug resolution; contract tests for every advertised method/filter/enum/default. Remove the nonfunctional SQL tool instead of adding raw SQL solely to satisfy it. Make setup plan/dry-run/apply explicit, genuinely non-mutating in check mode, atomic where possible, and failure-aware. Full current OpenClaw runtime compatibility remains untested.

### F11 — Medium: query analytics is present in source but not recording sibling route traffic

**Evidence:** `src/server.ts:66-77` registers the logging plugin in an encapsulated Fastify scope, then adds search/recall routes to the parent. Its hook is inside the child plugin (`src/services/querylog.ts:8-14`).

**Live result:** query log count was zero before and after three successful recall requests; existing suite requests had also left it empty. The plugin additionally cannot populate `result_count` from its current hook (`:25-40`).

**Fix direction:** install hooks in the route's actual scope (or intentionally use a non-encapsulating plugin), capture response/result metadata correctly, add a persistence assertion, and avoid storing raw sensitive queries by default. Add job/provider/retrieval outcomes, correlation IDs, and redacted structured errors.

### F12 — Medium: embedding backfill skips rows and has a broken events ordering assumption

**Evidence:** `tools/backfill-embeddings.ts:110-118` pages over `WHERE embedding IS NULL`, then successful updates remove those rows and increment OFFSET (`:134-144`). `ORDER BY created_at` is used for events even though their schema uses `occurred_at` (`migrations/004_structured_memory.sql:103-121`). The script is Gemini-specific and omits session messages/projects.

**Query-level reproduction:** 40 synthetic pending rows; first batch updates 20; next query with OFFSET 20 returns zero despite 20 remaining pending rows. No embedding call was made.

**Fix direction:** stable ID cursor or repeatedly claim a bounded first page; table-specific timestamps; retries/quarantine; checkpointed progress; shared provider abstraction; completion verified against remaining counts, not a success banner.

### F13 — High for runtime dependencies; medium for engineering hygiene: stale dependency and assurance baseline

**Live advisory findings:** four production flagged packages: `fastify`, `fast-uri`, `find-my-way`, and `form-data`, all high severity. The complete dependency tree has fourteen flagged packages, including critical ratings in the development Vitest/tinypool chain. These are advisory findings, not proven exploit paths for HexMem. In particular, dev-server/UI-specific advisories are not automatically production exposure.

The installed lockfile has Fastify 5.7.4; registry inspection offered 5.12.5 within the existing manifest range. Major upgrades are available for OpenAI, Vitest, TypeScript and other packages, but compatibility must be tested rather than blindly adopting latest. The provider clients and hardcoded model contracts require their own review.

There are no CI workflows, lint/typechecking gates for plugin/tools/tests, or provider-free full-suite configuration. Some tests can pass without asserting the intended behavior: graph assertions are conditional (`tests/phase4-recall.test.ts:184-187`), and type-filter checks accept an empty set (`:208-211`).

**Live validation examples:** malformed fact UUID and a negative list limit both returned 500 rather than a controlled 400. The API listens on all interfaces (`src/server.ts:117`) and reflects arbitrary CORS origins with credentials (`:39-43`). Rate limits are stored but not enforced. The development defaults should not be exposed beyond an explicitly trusted local context.

**Fix direction:** upgrade affected runtime dependencies first in tested slices; establish Node support policy; CI for fresh DB, source/compiled/image/package startup, security matrix, provider contracts, type/lint gates, and dependency audit. Add Fastify request/response schemas, consistent public errors, admin-controlled exposure/CORS, rate/size/concurrency bounds, and safe production bootstrap.

## What to keep vs. redesign

### Keep

- The product: shared, structured, explainable agent memory with explicit identities and scope.
- PostgreSQL + pgvector + pg_trgm, and the single-service modular-monolith shape.
- Typed records for facts, decisions, tasks, events and projects where they serve a real use case.
- REST/SDK/CLI as thin interfaces, and relationships stored in the same database.
- Existing integration tests as a starting point, after separating provider dependencies and adding meaningful assertions.

### Redesign the boundaries, not the entire stack

- **Authorization:** identity-derived scope and operation policy, not caller-controlled filtering.
- **Memory write path:** immutable source evidence + atomic ingestion + recoverable derived work.
- **Providers:** independently configured inference roles and versioned embedding spaces.
- **Truth lifecycle:** provenance, temporal validity, conflicts/supersession, explicit forgetting/deletion, and trustworthy decay.
- **Contracts:** common schemas across API, SDK, CLI and framework adapters.
- **Retrieval:** full content, evidence-preserving results, measured quality and explicit failure/degraded state.

A larger rewrite would add migration risk without resolving these design problems by itself. If future requirements justify a Rust component, establish those requirements and benchmark first; it is not a prerequisite for repairing this service.

## Recommended upgrade sequence and acceptance gates

### Phase A — Stabilization/hardening release

1. Enforce permissions and per-agent scope everywhere; restrict key administration.
2. Add shared request/response schemas and ownership checks for every relationship.
3. Fix compiled/image/package startup and a secure first-admin bootstrap.
4. Pin migration transactions to one client; add migration lock/checksums.
5. Refresh affected dependencies; add CI and a deterministic provider-free baseline.
6. Repair documented SDK/plugin contracts or remove unsupported promises.

**Acceptance:** fresh source and built image boot; installed CLI/SDK work under supported Node versions; two-agent/read/write/admin security matrix passes; migrations roll back under concurrency and serialize across starts; no unresolved applicable high/critical production advisories; all non-provider tests deterministic and green. Provider integration tests are separate and honest about availability.

### Phase B — Trustworthy memory engine

1. Provider-neutral, configurable embeddings/extraction/summaries with dimension/space compatibility checks.
2. Atomic message ingestion plus a PostgreSQL-backed durable outbox/leased worker; no extra broker required initially.
3. Validated, idempotent extraction with source-message references, confidence, failure state and review/trust policy.
4. Correct supersession/expiration/deletion/graph ownership semantics.
5. Correct decay overrides/transition timestamps and restart-safe resumable backfills.

**Acceptance:** provider outage/retry/restart tests preserve original messages and do not double-create derived items; invalid structured output is quarantined; model changes cannot mix spaces silently; expired/superseded/cross-scope records never leak into current recall; overrides hold during global maintenance; re-embedding accounts for every pending row.

### Phase C — Retrieval quality and useful integrations

1. Benchmark against a labeled, representative memory corpus: relevance, source fidelity, stale-memory suppression, precision/recall and latency.
2. Add full-content projections, bounded fusion/reranking, justified vector indexes, and batched graph expansion.
3. Build a framework-neutral MCP surface and explicit Hermes/OpenClaw adapters on the same tested contracts, if these are the desired clients.
4. Add concise operator inspection/export/deletion tools, privacy controls, and verified backup/restore before expanding administration UI.

**Acceptance:** measured improvement over the Phase B baseline; metadata/provenance reaches the consuming agent; adapters are exercised in their actual supported runtimes; export/delete/restore operations prove data completeness and scope.

### Relative effort and planning boundary

- Phase A is the smallest high-value workstream, but spans policy, packaging, migrations and contracts; it should be several small reviewable PRs, not one superficial patch.
- Phase B is the substantive engine upgrade and carries data migration/re-embedding risk.
- Phase C should be bounded by actual consumer use cases and benchmarks, not a catalogue of speculative features.

No calendar estimate is asserted here: current workload, required tenancy model, supported providers, compatibility commitments, and rollout environment have not been agreed. Phase A's failures are concrete enough to begin without those strategic choices.

## Evidence and cleanup

Full transient logs/probe scripts are currently in:

`/home/logan/.hermes/cache/scratch/hexmem-assessment-297f2df9193e/`

Key artifacts: `build.log`, `container-build.log`, `vitest-no-providers.json`, `runtime-probes.json`, `adapter-lifecycle-probes.json`, `dedup-race-probe.json`, `backfill-query-probe.json`, `npm-audit.json`, `npm-audit-production.json`, `npm-outdated.json`, and `server.log`. Scratch is automatically pruned; this report preserves the material findings and exact outcomes. It contains no generated credentials or real agent conversation records.

Both assessment containers were stopped and removed. The uniquely identified failed-build intermediate chain was removed. No unrelated services or containers were stopped. Dependencies and ignored build output remain in the new clone for follow-up work.

## Bottom line

**HexMem is salvageable and has a sensible foundation. Its next upgrade should make memory secure, correct, recoverable, and inspectable—not merely switch a model name or add more tools.**
