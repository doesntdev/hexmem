# HexMem

Multi-agent structured memory system — PostgreSQL + pgvector.

HexMem gives AI agents persistent, searchable memory with semantic embeddings, relationship graphs, and hybrid recall. Framework-agnostic with a REST API, TypeScript SDK, and CLI.

## Current Upgrade Status

The first four assessment checkpoints are implemented and independently reviewed:

| Checkpoint | Delivered |
|---|---|
| F01 — Authorization | Identity-derived agent scope, read/write permissions, related-record ownership checks, and fail-closed policies for undeclared API routes |
| F02 — Key administration | Global-admin-only credential administration, validated grants/expiration, metadata-only listings, and revocation checks |
| F03 — Production artifacts | Runnable compiled service, packaged SQL assets, installed SDK/types and CLI, non-root image, and explicit first-admin bootstrap |
| F04 — Migration safety | Single-connection transactions, serialized runners, immutable checksums, pinned legacy adoption, and read-only production startup verification |

**This is not whole-service production signoff.** F05–F13 remain open: provider/model and embedding compatibility, recoverable ingestion, recall validity, decay policies, retrieval correctness and bounds, client/plugin parity, analytics, backfills, dependencies, and deterministic CI/exposure controls.

See [REMEDIATION.md](REMEDIATION.md) for current acceptance boundaries and evidence. The [original assessment](hexmem-assessment-2026-10-07.md) describes the historical baseline, not the current implementation.

---

## Table of Contents

- [Current Upgrade Status](#current-upgrade-status)
- [For Users](#for-users)
  - [Quick Start](#quick-start)
  - [OpenClaw Integration](#openclaw-integration)
  - [CLI Reference](#cli-reference)
  - [SDK](#sdk)
  - [API Reference](#api-reference)
  - [Environment Variables](#environment-variables)
- [For Contributors](#for-contributors)
  - [Architecture](#architecture)
  - [Project Structure](#project-structure)
  - [Database Schema](#database-schema)
  - [Services Deep Dive](#services-deep-dive)
  - [Testing](#testing)
  - [Adding New Features](#adding-new-features)

---

# For Users

## Quick Start

### Prerequisites

- **Node.js** 20+
- **Podman** or **Docker** (for PostgreSQL)
- A compatible embedding provider for semantic search. Provider-free CRUD is available, but readiness does not certify working inference. See the [embedding limitations](#embedding-servicesembedding).

### 1. Clone & Install

```bash
git clone https://github.com/doesntdev/hexmem.git && cd hexmem
npm ci
```

### 2. Start PostgreSQL

The included `compose.yaml` runs PostgreSQL 16 with pgvector pre-installed:

```bash
# Using Podman (recommended)
podman compose up -d

# Or Docker
docker compose up -d
```

This starts a PostgreSQL container (`hexmem-db`) bound to **127.0.0.1:5433** with:
- User: `hexmem` / Password: `hexmem_dev` (override with `HEXMEM_DB_PASSWORD`)
- Database: `hexmem`
- pgvector extension pre-installed
- Persistent volume (`hexmem_pgdata`)

These are development credentials. If you override `HEXMEM_DB_PASSWORD`, also update the client connection URL. Do not use the Compose defaults for a deployed service.

Verify it's healthy:
```bash
podman exec hexmem-db pg_isready -h 127.0.0.1 -U hexmem -d hexmem
```

### 3. Configure

```bash
cp .env.example .env
```

Edit `.env` and set your embedding provider API key:
```bash
# Optional for provider-free CRUD; needed for Gemini embedding features
GEMINI_API_KEY=your_gemini_api_key_here

# Database — matches compose defaults, no changes needed
DATABASE_URL=postgres://hexmem:hexmem_dev@localhost:5433/hexmem
```

### 4. Start HexMem

```bash
npm run dev
```

Development startup applies migrations by default:
- Runs all SQL migrations (enables pgvector, pg_trgm, creates all tables)
- Starts listening on `http://localhost:3400`

The API binds **0.0.0.0**, not only loopback. Restrict development access to a trusted network. `.env.example` explicitly enables a development-only administrator bypass, not a production credential.

Verify:
```bash
curl --fail http://localhost:3400/health
```

`/health` reports database connectivity and the selected provider. HTTP 200 does not establish inference availability, embedding compatibility, or extraction quality. Create agents through `POST /api/v1/agents`; use the returned UUID in API `agent_id` fields and SDK memory/session operations.

### Production Build and First Administrator

For a source checkout (Node 20+):

```bash
npm ci
npm run build
export NODE_ENV=production
export HEXMEM_AUTO_MIGRATE=false
# Set DATABASE_URL through your operator-managed environment; never paste credentials into chat.
npm run migrate
mkdir -p "$HOME/.config/hexmem"
chmod 700 "$HOME/.config/hexmem"
npm run bootstrap-admin -- --output "$HOME/.config/hexmem/admin.key"

# In a separate protected environment, replace DATABASE_URL with the
# restricted runtime-role URL before starting the ordinary service.
npm start
```

The build emits `dist/src/` and `dist/sdk/`, including **all migration assets under `dist/migrations/`**. `npm start` runs the compiled service; it does not require TypeScript, tsx or development logging packages at runtime. Production startup verifies migration checksums without DDL by default; run `npm run migrate` separately with the operator role, then start the service with the runtime role. `npm run dev` remains the source-development path and applies migrations by default.

The explicit local bootstrap requires trusted database/operator access and POSIX private-file permissions. It creates the first unscoped administrator only when no active global admin exists, serializes concurrent attempts, and writes the generated key to a **new mode-0600 file**, never stdout. Existing files/symlinks are refused; no anonymous HTTP bootstrap exists. Use the file through a secret manager or protected environment to authenticate administrative clients. Do not commit or share it. If a COMMIT transport result is uncertain, the private file is retained: inspect database key metadata before retrying rather than assuming failure or deleting it.

For an installed npm artifact, the SDK exports are `hexmem` and `hexmem/sdk`, and the installed executables are `hexmem` and `hexmem-admin`:

```typescript
import { HexMem } from 'hexmem';
```

Build/pack from source with `npm pack`; prepack performs a clean compile and copies migration assets. Install the resulting local tarball in a consumer project; pushing to GitHub does not publish a new npm release. Installing the tarball requires only production dependencies. Imports do not bind ports, apply migrations, or schedule jobs. Run the installed administrator executable as `hexmem-admin bootstrap --output <new-private-file>` after migrations.

Build the production container with `podman build -t hexmem .` (Docker works with the same Dockerfile). It includes the compiled server, SDK, CLI, bootstrap and migration assets, defaults to `NODE_ENV=production`, and runs as the unprivileged `node` user. Supply a protected `DATABASE_URL` and expose the service only on an explicitly authorized network. Container setup must first run `node dist/src/db/migrate.js` with the migration role and `node dist/src/admin.js bootstrap --output <mounted-private-path>` with the trusted operator role, then start the ordinary service with its restricted runtime `DATABASE_URL`. The default production service verifies the ledger rather than applying DDL.

These delivery checks are not full production-security signoff. Dependency refresh, enforced quotas, provider compatibility, and deployment-role provisioning are separate remediation checkpoints. The migration runner serializes updated runners per database; do not mix old pre-lock releases with the new runner during rollout. Transactional DDL still takes ordinary PostgreSQL locks, so use a controlled deployment window for schema changes.

---

## OpenClaw Integration

The repository includes `openclaw-plugin/`, the `getOpenClawTools` SDK helper, and `tools/setup-openclaw.ts`.

**The standalone plugin/setup path is experimental and remains F10 work.** API field drift and setup/check behavior are recorded in the assessment; do not treat installation output or `--check` as integration acceptance. Setup can modify OpenClaw configuration, extension files, agent memory files, and HexMem records. Review its behavior and back up local configuration before running it. No live OpenClaw profile was modified during these remediation checkpoints.

The SDK helper returns `memory_store`, `memory_recall`, and `memory_update_core`; it is distinct from the standalone plugin. Plugin repair and a genuinely non-mutating setup check remain separate work.

### Standalone SDK Integration

For non-OpenClaw frameworks, use the installed SDK directly. From a built source checkout, import `./dist/sdk/index.js` instead. Supply an existing agent UUID through `HEXMEM_AGENT_ID` and a protected client credential through `HEXMEM_API_KEY`:

```typescript
import { HexMem } from 'hexmem';

const mem = new HexMem({
  baseUrl: 'http://localhost:3400',
  apiKey: 'your_api_key',
  agentId: process.env.HEXMEM_AGENT_ID!,
});

// Store memories during agent execution
await mem.storeFact({ content: 'User prefers dark mode', tags: ['preferences'] });

// Recall before responding
const context = await mem.recall('user preferences', { types: ['fact'] });
```

---

## CLI Reference

The CLI exposes the commands below. Set defaults with environment variables or pass flags. The example key is development-only; supply a protected credential outside development.

```bash
# Set defaults
export HEXMEM_AGENT=my-agent
export HEXMEM_URL=http://localhost:3400
export HEXMEM_API_KEY=hexmem_dev_key

# From a source checkout, build first, then use the compiled CLI
npm run build
npm run cli -- help
```

The `hexmem` executable below is available after installing the local tarball. The CLI attempts slug-to-UUID resolution before agent-specific commands; prefer UUIDs for predictable behavior.

### Commands

```bash
# Agent management
hexmem agents                              # List all agents
hexmem status                              # Agent status + memory counts + decay dashboard
hexmem stats                               # All agents with detailed stats

# Memory operations
hexmem store fact "pgvector supports HNSW"  # Store a fact
hexmem store decision "Use Fastify"         # Store a decision
hexmem store task "Deploy v2"               # Store a task
hexmem store event "Release shipped"        # Store an event

# Search & recall
hexmem search "database patterns"           # Semantic vector search
hexmem recall "auth decisions"              # Hybrid recall (semantic + keyword + recency)
hexmem recall "deploy" --types fact,task    # Filter to specific memory types
hexmem recall "api" --limit 20             # Adjust result count

# Session management
hexmem sessions                            # List recent sessions

# Maintenance
hexmem decay sweep                         # Run manual decay sweep
hexmem decay status                        # View decay lifecycle stats
```

### Flags

| Flag | Description |
|------|-------------|
| `--agent <slug-or-uuid>` | Override default agent |
| `--types <list>` | Comma-separated types to search |
| `--limit <n>` | Max results (default: 10) |
| `--tags <list>` | Comma-separated tags for storage |
| `--priority <n>` | Task priority |
| `--description <text>` | Description for storage |

There is no single-session detail command or JSON-output mode in the current CLI. Maintenance requires appropriate admin permission; an agent scope is never widened by that permission.

---

## SDK

TypeScript SDK for an installed local tarball. For a built source checkout, use `./dist/sdk/index.js` instead. Supply an existing agent UUID through `HEXMEM_AGENT_ID` (an application-provided example variable, not a server setting). The SDK does not automatically resolve a slug for memory/session operations. Provide `HEXMEM_API_KEY` through a protected client environment; the development bypass is not a production credential.

```typescript
import { HexMem } from 'hexmem';

const mem = new HexMem({
  baseUrl: 'http://localhost:3400',
  apiKey: 'your_api_key',
  agentId: process.env.HEXMEM_AGENT_ID!,
});

// ─── Session lifecycle ───
const session = await mem.startSession();
await mem.addMessage(session.id, { role: 'user', content: 'Deploy the app' });
await mem.addMessage(session.id, { role: 'assistant', content: 'Deploying now...' });
await mem.endSession(session.id); // Attempts session summarization

// ─── Store structured memories ───
await mem.storeFact({
  content: 'pgvector supports HNSW indexes for fast similarity search',
  tags: ['database', 'pgvector'],
});

await mem.storeDecision({
  title: 'Use Fastify over Express',
  decision: 'Fastify',
  rationale: 'Better TypeScript support, schema validation, faster benchmarks',
  tags: ['infrastructure'],
});

await mem.storeTask({
  title: 'Deploy production v2',
  priority: 90,
  status: 'not_started',
  tags: ['deploy'],
});

await mem.storeEvent({
  title: 'Database migration completed',
  eventType: 'milestone',
  severity: 'info',
  tags: ['ops'],
});

// ─── Recall with hybrid scoring ───
const results = await mem.recall('database performance', {
  types: ['fact', 'decision'],
  limit: 5,
  semanticWeight: 0.7,
  keywordWeight: 0.2,
  recencyWeight: 0.1,
});

// ─── Core memory (per-agent state) ───
await mem.updateCoreMemory({ current_task: 'deploying v2', mood: 'focused' });
const agent = await mem.getAgent();
console.log(agent.core_memory); // { current_task: 'deploying v2', mood: 'focused' }
```

SDK options are camelCase (`eventType`, `semanticWeight`, `includeRelated`); corresponding REST fields are snake_case. Session ingestion awaits embedding, extraction, and derived-item storage. It is not a durable background queue.

### Getting OpenClaw-Compatible Tools

```typescript
import { HexMem, getOpenClawTools } from 'hexmem';

const mem = new HexMem({ baseUrl: 'http://localhost:3400', apiKey: '...', agentId: process.env.HEXMEM_AGENT_ID! });
const tools = getOpenClawTools(mem);
// Returns tool definitions for: memory_store, memory_recall, memory_update_core
```

---

## API Reference

All endpoints require `Authorization: Bearer <key>` except `/health`.

Agent-scoped keys can access only their own agent and records. Omitting an agent filter on a list resolves to the key's scope; an explicit foreign scope is rejected with 403, and foreign resource IDs return 404. `read` permits reads, search and recall; `write` permits data changes. `admin` satisfies read/write but does not widen an agent-scoped key. Creating agents and administering API keys require a global administrator. New API routes are denied until an explicit access policy is registered.

### Agents

| Method | Endpoint | Description |
|--------|----------|-------------|
| `POST` | `/api/v1/agents` | Create new agent |
| `GET` | `/api/v1/agents` | List all agents |
| `GET` | `/api/v1/agents/:id` | Get agent (by UUID or slug) |
| `PATCH` | `/api/v1/agents/:id` | Update agent |
| `PATCH` | `/api/v1/agents/:id/core-memory` | JSON merge-patch on core memory |

### Sessions

| Method | Endpoint | Description |
|--------|----------|-------------|
| `POST` | `/api/v1/sessions` | Start a session |
| `GET` | `/api/v1/sessions` | List sessions (`?agent_id=`) |
| `GET` | `/api/v1/sessions/:id` | Get session details |
| `POST` | `/api/v1/sessions/:id/messages` | Add message (triggers extraction) |
| `GET` | `/api/v1/sessions/:id/messages` | Get session messages |
| `POST` | `/api/v1/sessions/:id/end` | End session (triggers summarization) |

### Structured Memory

Each memory type supports full CRUD:

| Method | Endpoint | Description |
|--------|----------|-------------|
| `POST` | `/api/v1/facts` | Create fact |
| `GET` | `/api/v1/facts` | List facts (`?agent_id=`) |
| `GET` | `/api/v1/facts/:id` | Get fact |
| `PUT` | `/api/v1/facts/:id` | Update fact |
| `DELETE` | `/api/v1/facts/:id` | Delete fact |

Same pattern for `/api/v1/decisions`, `/api/v1/tasks`, `/api/v1/events`, `/api/v1/projects`.

### Search & Recall

| Method | Endpoint | Body | Description |
|--------|----------|------|-------------|
| `POST` | `/api/v1/search` | `{ query, agent_id, table, limit }` | Direct vector search |
| `POST` | `/api/v1/recall` | `{ query, agent_id, types?, limit?, semantic_weight?, keyword_weight?, recency_weight? }` | Hybrid recall |

### Relationships

| Method | Endpoint | Description |
|--------|----------|-------------|
| `POST` | `/api/v1/edges` | Create a relationship edge |
| `GET` | `/api/v1/edges` | List edges |
| `GET` | `/api/v1/edges/graph/:type/:id` | Bidirectional graph traversal |
| `DELETE` | `/api/v1/edges/:id` | Remove edge |

### API Key Administration

Only a **global administrator** (an unscoped key with `admin` permission) can create, list, or revoke credentials. Agent-scoped admins cannot delegate keys; ordinary global read/write keys cannot manage them. Metadata is administrator-only and never returns the raw key or its hash.

| Method | Endpoint | Description |
|--------|----------|-------------|
| `POST` | `/api/v1/keys` | Issue a key; raw credential returned only here, with `Cache-Control: no-store` |
| `GET` | `/api/v1/keys` | Metadata only; optional `?agent_id=<uuid>` filter |
| `DELETE` | `/api/v1/keys/:id` | Revoke a key; subsequent authentication fails |

Issuance fields:
- `name`: required non-blank string, at most 200 characters.
- `agent_id`: existing agent UUID; omitted or `null` means explicit global scope.
- `permissions`: unique values from `read`, `write`, `admin`; omitted defaults to `['read', 'write']`. An explicit `[]` grants no access.
- `rate_limit`: integer from 1 to 2147483647; default 1000. This is validated policy metadata, not yet an enforced request quota.
- `expires_at`: future, calendar-valid RFC3339 timestamp with a timezone and optional millisecond precision; omitted or `null` means no expiry.

Malformed fields return 400 without issuing a key; a missing agent returns 404. Revoked, expired, or malformed legacy permission sets return 401. Key management is not anonymously bootstrapped: the development bypass works only in development; production uses the explicit local `hexmem-admin bootstrap` operator command. Existing credentials are not automatically revoked; audit previously issued global/admin keys before exposing the service.

### System

| Method | Endpoint | Description |
|--------|----------|-------------|
| `GET` | `/health` | Server health (unauthenticated) |
| `GET` | `/api/v1/decay/status` | Decay lifecycle dashboard |
| `POST` | `/api/v1/decay/sweep` | Trigger manual decay sweep |
| `GET` | `/api/v1/analytics/queries` | Analytics endpoint; persistence repair remains F11 |

---

## Environment Variables

| Variable | Default | Description |
|----------|---------|-------------|
| `PORT` | `3400` | Server port; API binds all interfaces |
| `NODE_ENV` | `development` | Set `production` explicitly for deployed services |
| `DATABASE_URL` | — | PostgreSQL connection string (required) |
| `HEXMEM_AUTO_MIGRATE` | `false` in production, otherwise `true` | Apply at startup or read-only verify; operator CLI always applies |
| `HEXMEM_MIGRATION_LOCK_TIMEOUT_MS` | `30000` | Migration lock-wait limit in milliseconds |
| `GEMINI_API_KEY` | — | Gemini embeddings and current extraction/summarization |
| `OPENAI_API_KEY` | — | OpenAI embedding adapter; see dimension limitation below |
| `EMBEDDING_PROVIDER` | `gemini` | `gemini`, `openai`, or `ollama` |
| `OLLAMA_URL` | `http://localhost:11434` | Ollama endpoint |
| `OLLAMA_MODEL` | `nomic-embed-text` | Ollama embedding model |
| `HEXMEM_DEV_KEY` | Unset | Explicit development-only bypass; set by `.env.example` |
| `HEXMEM_URL` | `http://localhost:3400` | CLI/SDK: API base URL |
| `HEXMEM_API_KEY` | CLI falls back to the development example key | CLI credential; SDK examples pass it explicitly |
| `HEXMEM_AGENT` | — | CLI: Default agent slug or UUID |

---

# For Contributors

## Architecture

```mermaid
graph TD
    subgraph Clients
        CLI["CLI (cli.ts)"]
        SDK["SDK (sdk/)"]
        Plugin["OpenClaw Plugin"]
    end

    subgraph API["Fastify API Server (server.ts)"]
        Auth["Auth<br/>API keys + dev bypass"]
        Routes["Routes<br/>agents · sessions · memory<br/>recall · search · edges · keys"]
        Middleware["Middleware<br/>Bearer token auth"]

        subgraph Services
            Extraction["extraction.ts — LLM extraction"]
            Summarizer["summarizer.ts — Session summaries"]
            Dedup["dedup.ts — Trigram + cosine dedup"]
            Decay["decay.ts — Memory lifecycle"]
            Jobs["jobs.ts — Background scheduling"]
            QueryLog["querylog.ts — Query analytics"]
        end

        subgraph Embedding["Embedding Layer"]
            Gemini["Gemini (gemini-embedding-001)"]
            OpenAI["OpenAI (text-embedding-3-small; dimension repair pending)"]
            Ollama["Ollama (local)"]
        end
    end

    subgraph DB["PostgreSQL 16 + pgvector + pg_trgm"]
        Tables["agents · sessions · session_messages<br/>facts · decisions · tasks · events<br/>projects · edges · api_keys · query_log"]
    end

    CLI --> API
    SDK --> API
    Plugin --> API
    Services --> Embedding
    API --> DB
```

### Request Lifecycle

1. **Auth** — `Bearer` token extracted, validated against `api_keys` table (or dev key bypass)
2. **Authorization and routing** — Operation/scope policy and record ownership are checked before handlers
3. **Embedding** — Write handlers await embedding where implemented
4. **Extraction** — Session messages trigger LLM extraction of facts/decisions/tasks/events
5. **Dedup** — New items are checked against existing memory (trigram + cosine similarity)
6. **Decay** — Background sweeper implements `active → cooling → archived`; effective policies/clocks remain F08

---

## Project Structure

```
hexmem/
├── src/
│   ├── server.ts           # Executable startup, migration verification and shutdown
│   ├── app.ts              # Fastify application factory + route registration
│   ├── admin.ts            # Explicit first-administrator bootstrap
│   ├── config.ts           # Centralized config from env vars
│   ├── cli.ts              # CLI interface (agents, recall, store, status, etc.)
│   ├── db/
│   │   ├── connection.ts   # PostgreSQL pool + query helper
│   │   └── migrate.ts      # Migration runner (reads migrations/*.sql)
│   ├── routes/
│   │   ├── agents.ts       # Agent CRUD
│   │   ├── sessions.ts     # Session lifecycle + message ingestion
│   │   ├── memory.ts       # Facts/decisions/tasks/events/projects CRUD
│   │   ├── recall.ts       # Hybrid recall (semantic + keyword + recency)
│   │   ├── search.ts       # Direct vector search
│   │   ├── edges.ts        # Relationship graph
│   │   └── keys.ts         # API key management
│   ├── services/
│   │   ├── auth.ts         # Bearer token auth + dev key bypass
│   │   ├── extraction.ts   # LLM-powered structured data extraction
│   │   ├── summarizer.ts   # Session summarization via LLM
│   │   ├── dedup.ts        # Syntactic (trigram) + semantic (cosine) dedup
│   │   ├── decay.ts        # Memory lifecycle sweeper
│   │   ├── querylog.ts     # Query analytics tracking
│   │   ├── jobs.ts         # Background job scheduler (decay sweeps)
│   │   └── embedding/      # Embedding provider abstraction
│   └── types/
│       └── index.ts        # Shared TypeScript types
├── sdk/
│   ├── index.ts            # SDK entry point + re-exports
│   ├── client.ts           # HexMem client class
│   ├── types.ts            # SDK types
│   └── openclaw-tools.ts   # OpenClaw tool definitions
├── tools/                 # Tracked build, setup and isolated-verification tools
├── tests/
│   ├── helpers.ts                 # Test utilities
│   ├── phase1-foundation.test.ts  # Agent + DB foundation tests
│   ├── phase2-sessions.test.ts    # Session lifecycle tests
│   ├── phase3-structured.test.ts  # Structured memory CRUD tests
│   ├── phase4-recall.test.ts      # Hybrid recall tests
│   └── phase5-sdk.test.ts         # SDK integration tests
├── migrations/            # Numbered SQL migrations (001-011)
├── compose.yaml           # Docker Compose for PostgreSQL
├── Dockerfile             # Production container build
├── tsconfig.json
└── package.json
```

---

## Database Schema

### Core Tables

| Table | Purpose | Key Columns |
|-------|---------|-------------|
| `agents` | Agent registry | `id`, `slug`, `display_name`, `core_memory` (JSONB) |
| `sessions` | Conversation sessions | `agent_id`, `status`, `summary`, `metadata` |
| `session_messages` | Individual messages | `session_id`, `role`, `content`, `embedding` |
| `facts` | Knowledge statements | `agent_id`, `content`, `subject`, `confidence`, `embedding` |
| `decisions` | Choices with rationale | `agent_id`, `title`, `decision`, `rationale`, `embedding` |
| `tasks` | Work items | `agent_id`, `title`, `priority`, `status`, `embedding` |
| `events` | Timestamped occurrences | `agent_id`, `title`, `event_type`, `severity`, `embedding` |
| `projects` | Grouping containers | `agent_id`, `name`, `status`, `metadata` |
| `edges` | Relationship graph | `source_type`, `source_id`, `target_type`, `target_id`, `relation` |
| `api_keys` | Auth keys | `key_hash`, `agent_id`, `permissions` |
| `query_log` | Query analytics | `agent_id`, `query_text`, `result_count`, `latency_ms` |

### Shared Columns

Memory records use these fields where applicable; not every table has an embedding:
- `embedding vector(768)` — current fixed dimension; OpenAI's 1536-dimensional adapter is incompatible until F05
- `decay_status` — `active`, `cooling`, or `archived`
- `agent_id` — scoping to a specific agent
- `created_at`, `updated_at`

### Migrations

Migrations live in `migrations/` and are copied unchanged into `dist/migrations/`. Filenames use a unique positive 3–6 digit numeric identity followed by lowercase descriptive text (for example `012_new_feature.sql`); the runner sorts by numeric identity. New migrations must append after the applied prefix—never edit, delete, rename, or insert before released SQL.

The runner leases one connection and holds a per-database advisory lock `(684257, 4)` before reading/changing `public._migrations`. Each SQL file and its checksum/ledger insert run in one transaction on that same connection. A failed file rolls back; prior successful files remain committed. Concurrent updated runners wait for that lock and recheck the ledger afterward. `HEXMEM_MIGRATION_LOCK_TIMEOUT_MS` defaults to `30000` and accepts a positive PostgreSQL-compatible integer; timeout fails without attempting migration DDL. Transactional DDL lock waits use that timeout too. The runner closes its migration session rather than returning uncertain transaction or lock state to the application pool.

The ledger records exact-byte SHA256 checksums. Startup/CLI fails before new DDL on changed applied bytes, missing historical baseline assets, or a non-prefix ledger. Only transactional SQL is supported: top-level `BEGIN`, `COMMIT`, `ROLLBACK`, savepoints, prepared transactions and similar transaction controls are rejected; PostgreSQL rejects nontransactional operations such as `CREATE INDEX CONCURRENTLY`. SQL literals, comments and PL/pgSQL bodies do not count as transaction control. Scripts are trusted operator code, not an untrusted SQL execution feature.

Old ledgers lack checksums. Only the eleven pinned historical-release hashes are adopted, with `legacy_adopted=true` and original IDs/timestamps retained. Unknown or altered old SQL fails closed. Adoption records provenance; it does **not** independently verify an old database's schema. Restore/audit original release assets and divergent deployment history—do not bypass drift checks by manually stamping a current checksum.

If a connection dies near COMMIT, the outcome may be uncertain. The runner never automatically retries: inspect the ledger and reconnect using the same immutable assets to determine what committed. Do not run an older unchecked release concurrently with this runner.

**Role separation:** `npm run migrate` always applies with its operator-supplied `DATABASE_URL`. Production startup defaults to `HEXMEM_AUTO_MIGRATE=false`: it requires a fully applied checksum ledger, runs verification in a read-only transaction, and never adds columns or applies pending SQL. A runtime role needs table DML/sequence access for the app and SELECT on `public._migrations`, not schema-owner privileges. Provision/grant those roles through the database administrator, using separate protected environments for migration and service commands. Explicit `HEXMEM_AUTO_MIGRATE=true` is available for development or trusted operator-managed startup; it requires DDL privileges and is not the production default. Both modes use the same migration lock/checksums. Role provisioning and actual deployment remain operator-managed.

```bash
# Run migrations manually
npm run migrate

# The runner is also used at server startup; SQL assets stay immutable.
node tools/verify-migrations.mjs .verification/migration-smoke

# Production startup verifies only; development applies by default.
```

---

## Services Deep Dive

### Hybrid Recall (`routes/recall.ts`)

The recall endpoint runs three parallel searches and combines them:

1. **Semantic** — Embeds the query via the configured provider, then runs pgvector cosine similarity (`1 - (embedding <=> query)`)
2. **Keyword** — Uses pg_trgm trigram matching (`similarity(content, query) > 0.1`)
3. **Recency** — Time decay over 90 days (`1 - age/maxAge`)

Final score: `semantic * 0.7 + keyword * 0.2 + recency * 0.1` (weights configurable per request).

Optional 1-hop graph traversal adds related items via edges.

### Extraction (`services/extraction.ts`)

When a session message is ingested, an LLM (Gemini) extracts structured data:
- Facts, decisions, tasks, events are automatically created
- Each extracted item gets auto-embedded and dedup-checked
- Extraction and derived-item storage are awaited by message ingestion; durable/idempotent recovery remains F06

Extraction and summarization are Gemini-only and currently hardcode `gemini-2.0-flash`, independent of embedding selection. Errors can become empty extraction or null summaries; these generation paths are not certified by readiness or the local transport fixture.

### Dedup (`services/dedup.ts`)

Two-stage deduplication:
1. **Syntactic** — pg_trgm trigram similarity ≥ 0.7
2. **Semantic** — pgvector cosine similarity ≥ 0.92

Detected duplicates are rejected or skipped by the relevant path. This is not a transactional race-proof deduplication guarantee; recoverable/idempotent ingestion remains F06.

### Decay (`services/decay.ts`)

Memory lifecycle engine:
- **Active** → **Cooling** → **Archived** based on configurable TTLs
- Items with high `access_count` are immune to decay
- Background sweeper runs periodically via `services/jobs.ts`
- Manual sweep available via `POST /api/v1/decay/sweep`

### Embedding (`services/embedding/`)

The current schema uses **768-dimensional vector columns**:
- **Gemini** (default) — `gemini-embedding-001`, requesting 768 dimensions. Shape matches the schema; real-provider availability/quality was not accepted by provider-free tests.
- **OpenAI** — `text-embedding-3-small`, 1536 dimensions. **Incompatible with the current schema**; do not treat this adapter as supported end-to-end until F05.
- **Ollama** — `nomic-embed-text` by default. Output depends on the model; other dimensions do not fit the schema.

The server selects `EMBEDDING_PROVIDER`; it does not automatically switch based on available keys. Embedding spaces are not versioned yet: do not mix providers/models in an existing vector corpus even when dimensions match. Some content updates retain stale embeddings; invalidation also remains F05.

---

## Testing

Use disposable databases, not production or shared developer data. The verification runners use rootless Podman, publish no host ports, clear inference credentials for runtime fixtures, and remove owned containers. Use **new dedicated output directories** for each run; `.verification/` is ignored. Package verification uses npm registry access to install dependencies.

```bash
# Start server first (tests hit the live API)
npm run dev

# Run all existing API tests against an explicitly started development server
npm test

# Disposable isolated verification of API/security behavior (rootless Podman)
node tools/test-isolated.mjs tests/authorization.test.ts tests/key-administration.test.ts

# Explicit synthetic provider transport; not cloud-model acceptance
node tools/test-isolated.mjs tests/session-ownership.test.ts --provider-fixture

# Actual compiled migration command: rollback, drift, legacy and concurrent-runner checks
node tools/verify-migrations.mjs .verification/migration-smoke

# Actual tarball install, CLI and public SDK/type declaration verification
node tools/verify-package.mjs .verification/package-smoke

# Production runtime against disposable PostgreSQL; no published host ports
node tools/verify-runtime.mjs .verification/package-smoke/consumer .verification/runtime-smoke

# Same installed artifact on Node 20
node tools/verify-runtime.mjs .verification/package-smoke/consumer .verification/runtime-node20 docker.io/library/node:20.20.2-bookworm-slim

# Build and exercise the actual default image command too
podman build -t localhost/hexmem-smoke .
node tools/verify-runtime.mjs image:localhost/hexmem-smoke .verification/image-smoke

# Full API compatibility; includes the expected absent-provider failures
node tools/test-isolated.mjs --output-dir .verification/compatibility-smoke

# Watch mode
npm run test:watch
```

Tests are organized by phase:
- **Phase 1** — Agent creation, DB connectivity, migrations
- **Phase 2** — Session lifecycle, message ingestion, extraction
- **Phase 3** — Structured memory CRUD (facts, decisions, tasks, events, projects)
- **Phase 4** — Hybrid recall, search, relationship graph
- **Phase 5** — SDK client integration

---

---

### Accepted Checkpoint Evidence

At F04 acceptance:
- **117/117** authorization/key-administration API tests passed.
- **3/3** session-ownership transport tests passed separately with the explicit local fixture.
- **21/21** compiled migration/database-role scenarios passed, including cleanup.
- Real tarball install, SDK declarations/imports, installed CLI/admin bootstrap, Node 20.20.2/24.15.0 runtimes, and the container's actual default command passed.
- Build, affected-test typechecks, syntax/diff checks, and separate specification/security and quality/reliability reviews passed.
- Full provider-free API compatibility: **198 total — 191 passed, 4 inherited absent-provider failures, 3 transport skips**. The three skips passed in the separate fixture run. The failures are extraction, summarization, and API/SDK semantic-search cases; this is not a green full-suite or real-provider acceptance claim.

No deterministic GitHub Actions pipeline has been established yet (F13). Deployment-role provisioning, live deployment, and transport fault injection at COMMIT are not claimed. See [REMEDIATION.md](REMEDIATION.md) for reproduction and acceptance details.

## Adding New Features

### Adding a New Memory Type

1. **Migration** — Create `migrations/NNN_<name>.sql` with the table (include `embedding vector(768)`, `decay_status`, `agent_id`)
2. **Route** — Add CRUD handlers in `src/routes/memory.ts` or a new route file
3. **Register and authorize** — Wire the route in `src/app.ts` and add an explicit access policy in `src/services/authorization.ts`
4. **Recall config** — Add the table to `RECALL_TABLES` in `src/routes/recall.ts`
5. **CLI** — Add the type to `src/cli.ts` store/recall commands
6. **SDK** — Add `store<Type>()` method in `sdk/client.ts`
7. **Test** — Add REST/public-client regression tests in `tests/`

### Adding a New Embedding Provider

1. Create `src/services/embedding/<provider>.ts` implementing the `EmbeddingProvider` interface
2. Register it in `src/services/embedding/index.ts`
3. Update config in `src/config.ts`

---

## License

HexMem is licensed under the [GNU Affero General Public License v3.0](LICENSE).

This means you can freely use, modify, and distribute HexMem, but if you run a modified version as a service (e.g., SaaS), you must make your source code available under the same license.

**For commercial licensing** (proprietary use without AGPL obligations), contact [d.logan.hart@gmail.com](mailto:d.logan.hart@gmail.com).
