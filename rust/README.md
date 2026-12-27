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
