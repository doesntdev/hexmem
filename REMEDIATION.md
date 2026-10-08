# Sequential assessment remediation

Source baseline: `f686faeddf135bdb07b2e1e3f53661b622ca98e6`.
Original assessment: `hexmem-assessment-2026-10-07.md` (historical evidence; do not rewrite original failures as current passes).

Run findings in order. Each checkpoint requires discriminating regression tests, implementation, review, compatibility checks, evidence, and an independently revertible commit. No deployment, live-profile changes, or production data migration is authorized by this local remediation.

Approved public test seams: existing REST API and affected public SDK/plugin contracts. Use an isolated disposable PostgreSQL/pgvector instance; do not send inference requests or use production credentials as part of security regression tests.

| Finding | Status | Acceptance boundary |
|---|---|---|
| F01 | Completed | Identity-derived scope + read/write permissions across every existing data route, child relation, graph, analytics and maintenance; denied requests leave data unchanged; legitimate same-agent access works |
| F02 | Pending | Admin-only key administration, validated issuance, no scope/privilege escalation |
| F03 | Pending | Source, compiled server, image, installed CLI and SDK startup/package smokes |
| F04 | Pending | Single-client atomic migrations, immutable checksums and concurrent-runner serialization |
| F05 | Pending | Configurable generation/embedding roles, versioned compatible embedding spaces, correct update invalidation |
| F06 | Pending | Validated, idempotent and recoverable message/derived-work lifecycle |
| F07 | Pending | Temporal eligibility, graph integrity and safe related hydration |
| F08 | Pending | Global/per-agent effective decay policies and transition clocks |
| F09 | Pending | Full content/provenance, input/fan-out bounds, explicit degraded ranking and measured retrieval baseline |
| F10 | Pending | SDK/CLI/plugin contract parity, non-mutating checks and truthful setup results |
| F11 | Pending | Persisted privacy-safe query analytics on actual route traffic |
| F12 | Pending | Complete checkpointed backfills across provider-supported tables |
| F13 | Pending | Tested dependency refresh, deterministic CI and validated exposure/input controls |

## F01 — scope and operation authorization

Policy: a credential's `admin` permission can satisfy read/write permissions but does not widen its agent scope. A global read/write credential retains explicit global data access; administrative creation remains separately controlled. Foreign resource IDs return 404; explicit foreign agent scopes return 403. Omitted list scope on an agent-scoped credential resolves to that agent, never to all agents. Resource ownership is checked before provider calls and data mutations.

Reproduce the provider-free API matrix with `node tools/test-isolated.mjs tests/authorization.test.ts`. The runner creates isolated disposable database/API containers, saves receipts under ignored `.verification/`, and removes its exact owned containers. No host ports are published and no inference credentials are passed.

Verification history: permission tracer RED (HTTP 200 instead of 403) then GREEN; scope tracer RED (foreign reads/unscoped lists leaked and read-only recall was wrongly denied) then GREEN. Initial independent review returned NEEDS_FIX for legacy edge conflicts/read eligibility and incomplete regression controls. Those findings have HTTP regressions: three legacy-edge failures reproduced before the fixes; the intermediate matrix had 59 passes after repair. Removing the project-child ownership filter caused exactly its new regression to fail; removing both related-recall ownership protections caused exactly the new related-content regression to fail. Both mutation probes were restored. That intermediate compatibility checkpoint had 133 passes and the same four baseline provider-dependent failures out of 137 tests (extraction, summary, API/SDK semantic search). It was superseded by the cumulative candidate below.

Legacy-invalid fixtures are seeded only in the explicitly disposable DB. Assertions stay at the API boundary; the conflict test repairs only the fixture owner after a denied request to inspect original metadata/weight through the API. Invalid endpoints are filtered before pagination and hydration; foreign-owned upsert conflicts return 404 rather than changing that record.

The next re-review found indirect foreign-child mutation through `ON DELETE SET NULL` and mismatched session-message ownership. Five new API regressions reproduced the deletion/list gaps. Deletion now locks its target and checks every existing foreign dependent on one database client before deleting; a concurrent fixture reference is observably blocked, committed, then rejected with 409 and unchanged API readback. Session lists, counts, extraction/summary contexts, and search/recall share same-agent parent eligibility. The expanded API matrix has 66 passing tests.

Run `node tools/test-isolated.mjs tests/session-ownership.test.ts --provider-fixture` for three additional passing transport-boundary tests. The explicit local transport echoes hydrated provider input into API-visible output and uses synthetic shape-only vectors. These tests prove input ownership filtering, not cloud-model availability/quality. Extraction leaked the foreign sentinel before repair; disabling summary ownership reproduced foreign-summary leakage; a semantic-search regression failed before adding the shared parent guard. No real provider credentials or network inference calls were used. The runner prevents `.env` loading and explicitly clears provider secrets.

Final cumulative compatibility: 140 passing cases, the same four baseline absent-provider failures, and three explicitly deferred transport cases out of 147. Those three cases pass in the separate local-transport run; they are not cloud-provider acceptance. Both independent specification/security and code-quality/reliability reviews passed on staged candidate `c7869c8d2d2f6be406662205fab736d9027f0ec1dc6b5038b96d1eac599e75e1`. The implementation remained unchanged after review. Source build, strict security/transport test typecheck, JavaScript syntax, diff checks and owned-container cleanup were verified at the final checkpoint.

Acceptance checkpoint: `fix/f01-agent-authorization`, commit subject `fix: enforce agent-scoped API authorization`. This log is committed with the reviewed implementation; later findings remain pending rather than being silently included in F01 acceptance.

F02 key issuance escalation remains explicitly open; this checkpoint does not claim the service is production-safe until key administration is also secured.
