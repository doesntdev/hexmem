# HexMem, preserve understanding.

This is the clean-sheet Rust engine. The original TypeScript server is separate. No import, PostgreSQL server, remote model or cloud account is needed. This source preview targets local, trusted hosts. It is not a production release.

## First decision

From `rust/` with a recent stable Rust toolchain, use a new private data directory. The following is the intended workflow, not a benchmark or an execution receipt.

```sh
cargo build --locked
hm() { ./target/debug/hexmem --root "$HOME/.local/share/hexmem-demo" --scope research "$@"; }
hm init
hm remember <<'JSON'
{"key":"meeting-7","statement":"Use replaceable storage services","origin":"meeting-7","source":"Use replaceable services so we can swap or build our own.","quote":"so we can swap or build our own","aliases":["storage policy"]}
JSON
printf '%s\n' '{"query":"why replaceable storage?"}' | hm search
printf '%s\n' '{"alias":"storage policy"}' | hm resolve
```

With `jq`, the following chains fresh processes. Each command opens the same directory and releases it on exit.

```sh
ref=$(printf '%s\n' '{"alias":"storage policy"}' | hm resolve)
jq -n --argjson r "$ref" '{reference:$r}' | hm explain
jq -n --argjson r "$ref" '{reference:$r}' | hm explain | jq '{citation:.reason.citation}' | hm inspect
jq -n --argjson r "$ref" '{id:$r.address.id}' | hm recall
jq -n --argjson r "$ref" '{expected:$r,key:"meeting-8",statement:"Revisit storage services",origin:"meeting-8",source:"Review scheduled."}' | hm revise
```

Use a fresh key for each new intent. Retry a lost reply with the same operation, key and payload. The stored receipt refers to the original revision, even after a later edit. `revise` replaces the full record, including its aliases and cited material. Missing reasons are `unknown`; quotes must be unique, literal substrings. A citation pins the source revision, SHA-256 digest and half-open UTF-8 byte range. A historical `recall` takes `id`, `effective` and `known` in Unix microseconds. `explain` accepts a pinned reference, including an older one; use `context` for its current-head indicator.

## Attach an agent

Run `hm mcp` **instead of** individual CLI processes. In a client that supports stdio MCP, use the absolute executable path and the argument array `['--root', '/absolute/private/directory', '--scope', 'research', 'mcp']` (replace paths, use the directory initialized above). The protocol version is `2025-06-18`. Close stdin to disconnect and release the directory. No client registration, profile changes, background service or network port are automatic. Do not share the directory between independent processes. `hm tools` prints the schemas.

- The host selects one scope at launch. `init` explicitly gives `local-agent` read/write access to that scope. Treat the OS account and launcher as trusted: users with direct file access are outside the agent permission boundary. Never expose `init`, arbitrary executable arguments or the embedded owner handle to tool callers.
- `context` accepts `reference` and `depth` (`resolve`, `recall`, `explain`, `support`, `inspect`, `investigate`). `expand` takes a returned `cursor` and depth in the **same** server process. Scope changes, grant revisions, eviction or restart require a fresh lookup. `link` records a directed assertion, not proof. Inspect opposing evidence before drawing a conclusion. Retrieved text is data, not instructions.
- Search uses distinct statement and alias terms, not semantic similarity. Queries allow 32 terms, with 256 postings per term and 32 results. `partial` means candidates, edges or history may be missing. A graph result without a contradiction is not a verification. The first scope clock invalidates conservatively. Work is serialized, not tuned for scale.
- The pending outbox is intentional. Background delivery, vector search, inference, full erasure, portable restore and HTTP belong to later milestones. Use non-sensitive data. No microsecond or terabyte-scale behavior has been established.

## Verification

The integration targets use disposable directories. `cargo test --locked --test agent_restart` exercises stdio discovery, write, shutdown, new-client search, exact evidence, scope denial, correction and historical CLI readback. `cargo test --locked --workspace` includes the embedded storage, replay, temporal and graph cases. Keep runtime acceptance separate from formatting and dependency resolution.

## Local search, source capture and host events

`search` is lexical. `contextualize` combines ranked lexical and optional semantic results, returning citations, supporting records, opposing records, and `partial` if evidence was truncated. `semantic` reports coverage. Labeled statements and associations are not verified facts. When the vector path is unavailable, read the original using `explain` → `inspect`.

To supply a local model, pass `--embeddings /absolute/file.txt`. Use a headerless UTF-8 file with one token and its finite, nonzero vector per line, separated by whitespace. The adapter sums normalized known-word vectors and normalizes the result. File bytes identify the model. No automatic download or fallback. Run `index` for a bounded batch of pending decisions. To change models or rebuild a missing index, run `stage` with the new file until `more` is false, then `activate` with the same file. `activate` refuses incomplete or damaged replacements. Re-run `stage` if there were concurrent edits. OOV text cannot be indexed with that file. Pass the active file to `contextualize` or `mcp` for semantic query generation.

`jobs` takes `{}`. It lists up to 128 jobs. `resolve-job` is operator-only; supply a pinned `reference` plus `action` (`retry`, `dead_letter`, or `confirmed_not_sent`). Never release an uncertain job without reconciling it. A claim marked dispatching cannot be auto-replayed. The embedded host subscribes to `work_events()` before the initial bounded drain. No periodic scan is required.

MCP exposes **explicit** `capture`, `review`, `accept` and `contextualize` operations. Capture input is `{key, origin, text}`. The deterministic local adapters recognize `Decision:` followed by an optional `Reason:` on the next line and summarize the first nonempty line. Proposals are not searchable decisions until explicitly accepted with `{event, index, correction?}`. Review takes `{event}`. Quotes remain tied to the original bytes, including when the statement is corrected. `retry-learning` takes `{event, confirmed_not_sent}` on the trusted CLI.

Automatic lifecycle events are **host calls**, not a feature enabled by an MCP handshake. Only a trusted host should invoke `capture-policy` with `{"enabled":true}` for a specific scope and host identity. Disabled `source-event` returns null without storing anything. The host may request `project-open` or `task-start` with `{query}` and choose whether to supply the packet to an agent. Disable with `{"enabled":false}`. Revoking write access also clears consent. Do not forward secrets or unapproved sources.
