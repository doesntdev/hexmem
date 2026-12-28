# HexMem, preserve understanding.

This is the Rust engine for HexMem v3. It includes local keyword search, the English Blink-8M INT8 encoder and an evidence store. It does not require the separate TypeScript server, PostgreSQL or cloud inference. This development build targets local, trusted hosts.

[Guided setup](#guided-setup) · [Upgrade v3](#upgrading-an-existing-v3-connection) · [First decision](#first-decision) · [Search and coverage](#local-search-source-capture-and-host-events) · [Benchmarks](PERFORMANCE.md#local-retrieval-benchmark) · [Hermes on Linux](#native-hermes-tool-access-linux)

## Guided setup

From `rust/`, run `cargo run --release --locked --bin hexmem -- setup` to launch the same wizard as a native release. A downloaded binary accepts `setup` directly. No `--root`, `--scope`, manual `init`, Git checkout or model download is required when using a native release. On WSL, SSH or a container, install on the side that runs the MCP subprocess. Windows and macOS support is not implied by a Linux build; check the published release matrix.

| Operation | Effect |
| --- | --- |
| `hexmem setup --dry-run --json` | Shows client names, binding IDs, available modes, the bundled embedding space and kit digests without opening a database or loading the model. |
| `hexmem model-info` | Prints the bundled model revision, file hashes and license notices. No setup or store required. |
| `hexmem setup` | Select targets → choose what they may save → review and apply. Space toggles, Enter continues, **b** goes back and **Esc** cancels. Apply one policy to new targets or choose separately. Press **d** to show the file changes, then **a** to apply. Use `--plain` for a numbered interface. Missing clients can be located by configuration directory. |
| `hexmem doctor --json` | Compares receipts and files, checks for known overrides, and probes a running private owner without starting one. An idle connector is not a failed installation. `tools_seen` means a tool catalog was requested; it does not prove an agent followed the instructions. |
| `hexmem uninstall` | Disconnect only selected owned integrations. Never erase memory. Remove a Claude marketplace or an imported manual entry in the client too. |

Setup stages an immutable version under the user's data directory: `$XDG_DATA_HOME/hexmem` (default `~/.local/share/hexmem`), `~/Library/Application Support/HexMem`, or `%LOCALAPPDATA%\HexMem`. Use the absolute command printed after setup if `hexmem` is not on PATH or names the separate v2 package. The installer does not change shell startup files. To update, run setup from the new verified executable and choose **Repair or update** for each managed target. The old executable is kept for existing references. **Keep unchanged** does not update a target.

The review covers the destination, permissions and files. A private recovery journal holds the previous file contents during each change. An interruption can be recovered on the next setup. If someone edits the same section, stop and reconcile it rather than restoring an entire old configuration. Preserve the private journal; it may include sensitive settings. A failed target does not erase earlier successful targets. An unknown old store or a lost registration is not permission to issue fresh write grants.

### Upgrading an existing v3 connection

1. **Keep the old executable and private data directory.** Close other sessions using that store. Back up the configuration and store before switching. Never reinitialize a populated directory. The new client will not forward to an older owner that can miss results above 512 vectors. A busy-directory or version error means the old owner must exit first. This procedure is for v3, not the separate v2 database.
2. **Install alongside the old version.** Both sides of the [retrieval fix](PERFORMANCE.md#local-retrieval-benchmark) report `3.0.0-dev.2`. Verify the source revision or executable checksum, not just `--version`. Check the new executable with `hexmem model-info`. It lists `minishlab/blink-8M-int8`, the pinned revision and the three [asset hashes](models/blink-8M-int8/NOTICE.txt). The model files total about 8.4 MB; this is not the size of the whole executable.
3. **Select the right path.** For a managed connection, run the new executable's `setup` and choose **Repair or update**. For an existing manual MCP registration, change only its absolute executable path. Preserve the arguments, private root, scope, tool allowlist and save policy. A legacy Linux `hermes-mcp` registration stays manual; don't create a second managed store for it.
4. **Reconnect and verify.** Open a new session and ask about an existing decision using different wording. Check `contextualize.semantic` and the returned revision. `ready` confirms the index is available; `partial` may mean it is catching up. `index_status` with the original reference checks one decision. Verify a documented reason through `inspect`.

If `semantic` is `unavailable`, check that the running server is the new executable, not just the command on your shell's `PATH`. An existing custom index needs its [matching model or an explicit switch](#model-selection-and-upgrades). To roll back a manual upgrade, close the new clients, point the command at the retained executable and reopen them. Do not delete or overwrite the store.

For a **manual** `hermes-mcp` upgrade on Linux, replace `NAME` with the profile name and use the new absolute executable path. Confirm the first command points to your existing manual installation. Keep that path for rollback. Never replace the whole `mcp_servers` entry.

```sh
hermes -p NAME config get mcp_servers.hexmem.command
hermes -p NAME config set mcp_servers.hexmem.command /absolute/path/to/new/hexmem
hermes -p NAME mcp get hexmem --probe --json
```

Check `probe.ok`, not just the exit code. Check that the client can call `contextualize` too. A new process can see the new binary before an open chat reconnects. If tools are missing, check the active profile and refresh the MCP connection before trying a new chat.

### Clients and permissions

- **Hermes:** selects a home from `HERMES_HOME` or `~/.hermes` and named `profiles/` directories. Adds `mcp_servers.hexmem`, two skills for writers (only recall for readers), and only the short `hexmem-policy` to `skills.auto_load`. Existing Linux `hermes-mcp` registrations are not adopted or replaced. Start a fresh session. The manual mode uses native untrusted-server approvals.
- **Codex CLI:** adds a `[mcp_servers.hexmem]` table and a marked section to the effective user instruction file in `CODEX_HOME` (normally `~/.codex`). Uses the client's private `skills/` compatibility directory rather than writing to the shared `~/.agents/skills/` tree. Confirm visibility with `/skills`. Save-on-request uses per-tool `prompt` rules.
- **OpenCode v2:** uses the global configuration root and preserves comments in JSONC. It adds a local command array, scoped permissions for `hexmem_remember` and `hexmem_revise` when applicable, native `skills/` and a marked `AGENTS.md` section. A matching project configuration can override global settings. Resolve conflicts before activation.
- **Claude Code:** stages `hexmem@hexmem-local` in a user-private local marketplace, not the shared Claude skills root. Follow the two native approval commands shown in setup. Check `/mcp` and plugin skills in a new session. The wizard does not edit Claude's permission database. Removing the bundle and removing native marketplace registration are separate actions.
- **Manual imports:** Cursor, Gemini CLI, native VS Code / Copilot, OpenClaw and Claude Desktop have individual read-only exports. Each choice produces its own `mcp.json`, `instructions.md`, recall skill and private binding. The OpenClaw entry uses `mcp.servers`; the Copilot entry uses native Copilot Global, not the legacy editor format. **Other local MCP app** generates a generic `mcpServers` entry. Merge only the named entry in the app; do not replace a client’s whole file or copy one export to multiple clients. These options do not imply native approval, automatic saving or cloud connectivity. A new private read-only store starts empty. Do not expose the private HTTP API to the network.

New writers first receive a read-only connection. Open the selected host, load the HexMem tools and confirm the intended rules are active. For **Save when I ask**, verify the client actually asks before writes; remove any conflicting remembered approvals or bypass settings. For automatic use, approve only final, non-sensitive decisions the user confirms. Never retain secrets, personal data, drafts or chats. Close the client before selecting **Finish setup** so setup can safely check the grant generation. Restart the client to refresh its catalog. `doctor` cannot activate writes. Managed writes recheck the registered files and known overrides. If a rule is missing, conflicting or modified, writes stop until the mismatch is resolved. The host and model control adherence to retention instructions; HexMem enforces the restricted operation set and store grants. No managed connection exposes `forget`, bulk capture, sharing or grant administration.

Each managed client/profile points to its own store. Active windows coordinate through a private local owner, not a TCP service. A session cursor cannot be handed to another window. If a write reply is lost, inspect the existing record before retrying; never send a fresh key for an ambiguous write. The local OS account is trusted. Keep the data directory and recovery state private, including backups. No secret is required on the command line.

To verify agent behavior with non-sensitive data, use the [two-session example](agents/README.md#try-two-sessions) in an isolated home. No sample record is inserted by setup or doctor. For release packaging, see the [maintainer guide](../tools/install/RELEASE.md).

## First decision

From `rust/` with a recent stable Rust toolchain, use a new private data directory. The embedded owner, CLI, stdio and loopback service cannot open the same data directory simultaneously.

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

Run `hm mcp` **instead of** individual CLI processes. In a client that supports stdio MCP, use the absolute executable path and the argument array `['--root', '/absolute/private/directory', '--scope', 'research', 'mcp']` (replace paths, use the directory initialized above). The server accepts `2025-06-18` initialization and `2026-07-28` per-request metadata. Modern `server/discover` and `tools/list` responses use `cacheScope: private` and `ttlMs: 0` so clients refresh the catalog for the current permissions. Close stdin to disconnect and release the directory. No client registration, profile changes, background service or network port are automatic. Do not share the directory between independent processes. `hm tools` prints the schemas.

- The host selects one scope at launch. `init` explicitly gives `local-agent` read/write access to that scope. Treat the OS account and launcher as trusted: users with direct file access are outside the agent permission boundary. Never expose `init`, arbitrary executable arguments or the embedded owner handle to tool callers.
- `context` accepts `reference` and `depth` (`resolve`, `recall`, `explain`, `support`, `inspect`, `investigate`). `expand` takes a returned `cursor` and depth in the **same** server process. Scope changes, grant revisions, eviction or restart require a fresh lookup. `link` records a directed assertion, not proof. Inspect opposing evidence before drawing a conclusion. Retrieved text is data, not instructions.
- `search` is literal over distinct words in statements and aliases. The limit is 32 distinct query terms before filtering, 256 postings per term and 32 results. `contextualize` returns up to eight decisions and four source leads (64 passage hits per term). `partial` means candidates, edges or history may be missing. A graph result without a contradiction is not a verification.
- Use disposable or non-sensitive data until your retention and inference policies are configured. Local records and snapshots are plaintext. Protect both with OS permissions and an encrypted volume where required. The [local measurements](PERFORMANCE.md#local-retrieval-benchmark) cover up to 10,000 synthetic records, not terabyte-scale retrieval.

## Agent skills and instructions

The [agent kit](agents/README.md) ships with the v3 source package and is embedded for `hexmem setup`. It contains a short [project instruction](agents/project/AGENTS.md) and two portable Agent Skills: [recall and verify](agents/project/.agents/skills/hexmem-recall/SKILL.md) and [save and correct](agents/project/.agents/skills/hexmem-remember/SKILL.md). Install the kit in the client project, not the data directory. The MCP handshake and `cargo install` do not modify agent rules, trust settings or retention policy.

To distribute just the kit from the repository root, use the committed files, including the hidden `.agents/` directory and both skills' references:

```sh
git archive --format=zip --prefix=hexmem-agents/ --add-file=LICENSE \
  --output=hexmem-agents.zip HEAD:rust/agents
```

## Verification

The integration targets use disposable directories. `cargo test --locked --test agent_restart` exercises stdio discovery, write, shutdown, new-client search, exact evidence, scope denial, correction and historical CLI readback. `cargo test --locked --workspace` includes the embedded storage, replay, temporal and graph cases. Keep runtime acceptance separate from formatting and dependency resolution.

## Local search, source capture and host events

`contextualize` combines keyword ranks with offline semantic ranks, then retrieves authorized current decisions and their evidence. For queries with more than two distinct words, it skips common English fillers such as “the” and “for” in both keyword lookups if any other words remain. It keeps negations like “not” and sends the full question to the encoder. A lexical hit wins a tie against a semantic-only match. Use `search` for literal words and `resolve` for an exact alias.

The built-in English encoder is [Minish Lab Blink-8M INT8](models/blink-8M-int8/NOTICE.txt), with 256 dimensions. The executable includes the tokenizer, weights and configuration. It needs no Python, GPU, model server or first-use download.

- **What is indexed:** decision statements, not transcripts or the entire source. Exact quotes are still read from the cited revision. Similarity can return a related but different decision, especially if word order changes. Verify the statement, date and source.
- **When:** `connect`, `hermes-mcp`, `mcp` and `serve` process up to 32 pending decisions at startup. The store owner continues draining the backlog and wakes on commits. Additional windows use that same owner. Index maintenance does not give a read-only agent permission to save or edit a decision.
- **One-shot CLI:** `remember`, `revise`, `accept` and `observe` process a bounded batch after a successful commit. `contextualize`, `task-start` and `project-open` do so before retrieval. For a large backlog, leave a server connected or run `index` in separate batches of up to 128 until `indexed` and `failed` are both zero. Inspect `jobs` for unresolved work.
- **Receipts:** `indexing: pending` describes commit time. To check a specific revision, give `index_status` its complete `reference`. In a model-enabled server, `wait: true` waits up to five seconds for that record. A pending or failed projection does not undo the save.
- **Coverage:** `contextualize` reports `semantic: ready`, `partial` (incomplete or changing projections, or fewer candidates than requested from an index window), or `unavailable` (no usable encoder or incompatible index). `search` reports stored index coverage but does not run a semantic query. Lexical matches, direct reads and `explain` → `inspect` remain available even without vectors.

### Model selection and upgrades

The default is Blink. For an ordinary scoped CLI, `mcp` or `serve` command, `--no-embeddings` disables embedding and automatic indexing for that invocation without deleting saved data. Alternatively, `--embeddings /absolute/file.txt` selects a custom headerless UTF-8 file of `token v1 ... vN` rows. Known word vectors are normalized before summing and the result is normalized again. Malformed files are rejected; unknown-only input cannot be indexed. Managed and profile-bound connections use the bundled model and do not accept model overrides from tools.

A different model or preprocessing version never overwrites an active index automatically. Use the same custom file on each invocation, or stop all connections and switch explicitly: run `stage` with the desired model until `staging.more` is false, then `activate` with the same selection. Omit `--embeddings` on both to return to Blink. A partial or damaged replacement cannot be activated. Repeat `stage` if an edit intervened. The source, history, grants and recorded reasons are not replaced.

`jobs` takes `{}`. It lists up to 128 jobs. `resolve-job` is operator-only; supply a pinned `reference` plus `action` (`retry`, `dead_letter`, or `confirmed_not_sent`). Never release an uncertain job without reconciling it. A claim marked dispatching cannot be auto-replayed. The embedded host subscribes to `work_events()` before the initial bounded drain. No periodic scan is required.

MCP exposes **explicit** `capture`, `review`, `accept` and `contextualize` operations. Capture input is `{key, origin, text}`. The deterministic local adapters recognize `Decision:` followed by an optional `Reason:` on the next line and summarize the first nonempty line. Proposals are not searchable decisions until explicitly accepted with `{event, index, correction?}`. Review takes `{event}`. Quotes remain tied to the original bytes, including when the statement is corrected. `retry-learning` takes `{event, confirmed_not_sent}` on the trusted CLI.

Automatic lifecycle events are **host calls**, not a feature enabled by an MCP handshake. Only a trusted host should invoke `capture-policy` with `{"enabled":true}` for a specific scope and host identity. Disabled `source-event` returns null without storing anything. The host may request `project-open` or `task-start` with `{query}` and choose whether to supply the packet to an agent. Disable with `{"enabled":false}`. Revoking write access also clears consent. Do not forward secrets or unapproved sources.

## Standalone API and credentials

`cargo install --locked --path . --root /private/install` installs `bin/hexmem` under a prefix you choose. The package's migrations are embedded. After `init`, run `hm serve` to bind only IPv4 loopback, on a dynamic port (`--port` can specify one). The startup JSON identifies the address and a private, per-run credential file. Read that file inside the client, never paste it in chat, a URL, a command argument or a log. Send `Authorization: Bearer *** contents>` to `GET /v3/tools` or `POST /v3/tools/{tool}` with the tool arguments as an `application/json` object. Browser cross-origin calls and owner operations are not exposed. The authenticated process uses the launch scope, not a client-supplied identity. Do not proxy or publish this local transport.

Delete that run's credential file to revoke access. Requests already admitted may finish; reconcile ambiguous writes with their original key. Stop with Ctrl-C or SIGTERM. A new process creates a new credential; an old one cannot authenticate it. Revocation, restarts and disconnection do not erase memories. To uninstall, stop the process, retain or export the data, then use `cargo uninstall --root /private/install hexmem`. Remove only a disposable data directory you created for this purpose.

## History, withdrawal and offline transfer

`forget` takes `{reference}` for the exact current revision. Only the chain's author or a scope administrator can withdraw it. This removes all revisions, receipts, links, proposals and search visibility, blocks key replay and queues derived files for the operator. Run `purge` with `{}` until `removed` is zero. Independent siblings from a shared source retain their own copies; the receipt reports that count. Clearing a retention policy can reverse cooling or expiry, not withdrawal. Logical deletion does not securely erase filesystem blocks, WAL history, separate archives or exported copies.

For scoped Linux transfer, choose a new private file and a nonexistent target **outside** the original root:

```sh
hm --snapshot "$HOME/hexmem-transfer.json" export
hm --snapshot "$HOME/hexmem-transfer.json" --destination "$HOME/.local/share/hexmem-restored" restore
```

Run both against the original workspace. The owner's current export registry and withdrawal ledger are required. Any intervening withdrawal calls for a new export. A detached snapshot cannot self-authorize a restore. Keep it quarantined if that ledger is unavailable. The destination cannot replace an existing directory. Re-run `init` for the restored root to grant a new host binding, then connect to index the restored decisions with the bundled model or select an explicit replacement. Prior grants are metadata only. Historical authors become inert provenance; the owner administers imported records. Restore is a logical transfer, not disaster recovery. Keep snapshots as private as the original source. Delete obsolete exports according to your backup policy.

## Finding a reason without inventing one

`contextualize` separates `matches` (ranked decisions with explicit evidence) from `leads` (word matches in original, explicitly submitted source passages). A lead may guide investigation. It does **not** change the decision's `reason` from `unknown`. Open its citation with `inspect`, as for an explicit quote. Revisions are pinned and access is checked again. Raw capture events and unrelated text from accepted proposals are excluded from this index. Only attach a full source to `remember` or `revise` when it is appropriate to share its passages throughout the scope.

The passage index stores word positions, not another plaintext copy. It indexes up to 8,192 term/line pairs per record, honors UTF-8 byte boundaries, reads up to four leads, and reports `partial` when work was bounded. The agent is responsible for distinguishing what the source actually states from a proposed explanation.

## Claims and checks

`basis` distinguishes an asserted record, an inferred proposal accepted by a reviewer, and a verbatim observation recorded by a trusted host. A human correction is a new assertion. A quoted motive explains why a choice was made; it does not prove the choice worked. `contextualize` separates `supporting`, `opposing` and `verifications`. A live observation can support verification and still be disputed. An observation is evidence of what the host recorded, not proof of its own accuracy.

Local operators can supply `observe` with `{key, origin, text}`, then `verify` with `{subject, observation}` where both values are pinned references. These operations are intentionally outside MCP and HTTP. Agent-side `link` cannot elevate an assertion to a verification. The trusted operator and data-directory owner must not be delegated to the agent.

## Embedded adapter boundaries

`Config::with_sql` accepts a trusted `sql::Provider` for the local SQLite-compatible dialect. A session must be isolated, support positional binds, migrations and streamed rows, and roll back unfinished transactions on drop. Turso is the shipping adapter. Its retrieval queries depend on SQLite-style composite primary-key index names, `INDEXED BY`, `VALUES` common table expressions and `CROSS JOIN` loop ordering. The store must have only one writer: all changes go through its owning `Engine`.

`Config::with_index` accepts an `IndexFactory` building numeric-slot indexes over normalized, scoped windows; the engine still checks live heads, grants, revision and score bounds. The default `FlatIndex` scores every eligible vector with VecStore’s SIMD dot product on normalized vectors. It reads bounded pages instead of excluding distant buckets. Hosts can still opt into approximate HNSW within each window with `Config::with_index(VecStoreIndex)`. No new embedding generation or file conversion is necessary. See [retrieval measurements](PERFORMANCE.md#retrieval-regression-benchmark) for the cache limits and benchmark command.

Model roles are separately replaceable via `Embedding`, `Extract`, `Summary` and `CitationGenerator`; do not expose these configuration choices as agent tool arguments.

## Native Hermes tool access (Linux)

`hermes-mcp` is the same 16-operation MCP catalog with a profile-bound, concurrent stdio transport. It runs Blink inside the elected profile owner for `contextualize` and pending decision indexing. It does not change Hermes' memory provider, read or import its memories, inject matches into every prompt, capture conversations, register a scheduled job or contact a remote model. Close all old attachments before switching executables. Even an older owner with the same Blink model can use the previous ranking algorithm. Keep the existing private root and scope when updating.

The host supplies a separate private directory and scope for each agent profile. The gateway and CLI may hold connections at the same time. The first client owns the database; later clients route tool operations to that owner over a same-UID Linux abstract Unix socket. Each stdio stream negotiates its own MCP session. If the owner exits, the next operation can acquire the database. An interrupted operation is not retried: inspect the outcome and reuse the original key for an exact replay. Reacquire context cursors after an owner change. The original exclusive `mcp` and HTTP modes are unchanged. Stop all profile attachments before using owner-only offline maintenance on that database.

For a **new** profile, use its real `hermes -p NAME config path` parent as `HERMES_HOME`. The launcher must supply that exact home, and the root must be its non-symlink `hexmem` child. Provision with `hexmem --root "$HERMES_HOME/hexmem" --scope "hermes-$NAME" init` once, in a new directory, not at every launch. `init` grants a local writer and must not be used to silently reset an existing grant. Register an absolute executable outside the build tree using Hermes' native `mcp_servers.hexmem` configuration. The argument list is `["--root", "<absolute-profile-home>/hexmem", "--scope", "hermes-<profile-name>", "hermes-mcp"]`. Keep the server enabled, pin `tools.include` to the operations below, set `tools.resources` and `tools.prompts` to false and disable `sampling.enabled`, `elicitation.enabled` and parallel tool calls. Use a valid private scratch directory for `TMPDIR`. Verify with `hermes -p NAME mcp get hexmem --probe --json` and confirm that the probe itself succeeded. Do not copy a different profile's root, arguments or records.

| Purpose | Operations |
|---|---|
| Find and recover a decision | `search`, `resolve`, `recall`, `contextualize` |
| Explain it and check the passage | `explain`, `inspect`, `context`, `expand` |
| Preserve or correct a record | `remember`, `revise`, `link` |
| Review an explicit source | `capture`, `review`, `accept` |
| Inspect processing or withdraw a record | `index_status`, `forget` |

Hermes exposes names such as `mcp__hexmem__contextualize` through tool search. Consult the live schema. Use `forget` only on explicit direction: it withdraws the **entire** revision chain. All sessions and delegates using the same profile operate as that profile's local agent. Restrict the toolset for untrusted contexts. Profiles provide routing isolation, not security against another process with the same OS account. The data directory is private, but not encrypted by HexMem.

Removing only the connection with `hermes -p NAME mcp remove hexmem` leaves the database intact. Start a fresh session if an old one retains its tool list. No Hermes source patches or always-on service are required.
