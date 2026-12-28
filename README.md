[![HexMem. Your agent remembers why.](site/cover.png)](https://doesntdev.github.io/hexmem/)

# HexMem, preserve understanding.

HexMem gives AI agents local memory across sessions. Save a decision and the words that explain it. A fresh chat can find it in different words, check the original passage and see what changed.

**Semantic search is built in.** Blink-8M INT8 runs on your CPU. No model download, GPU, inference server or API key is needed for recall. HexMem combines meaning with keyword matches and keeps the recorded source separate from the model's ranking.

**[Try the interactive demo](https://doesntdev.github.io/hexmem/#demo)** · [Benchmarks](rust/PERFORMANCE.md#local-retrieval-benchmark) · [Rust guide](rust/README.md) · [Connect an MCP client](rust/README.md#attach-an-agent) · [Agent skills](rust/agents/README.md) · [Hermes on Linux](rust/README.md#native-hermes-tool-access-linux)

## What survives a new chat?

In the [example project](https://doesntdev.github.io/hexmem/#demo), a new agent asks: *Can we remove the CSV export?*

- **Decision:** Keep the CSV export alongside the new API.
- **Recorded reason:** “The payroll team imports that file every Friday. Their system cannot read the API yet.”
- **Source:** `rollout-notes.md`, revision 1, UTF-8 bytes `[55, 141)`. `inspect` reopens the cited passage and checks it against the saved source.

The demo replays real MCP responses from fictional notes. Try **“How do we avoid double billing?”** The keyword search found no matching statements or aliases. `contextualize` ranked the payment-retry decision first and returned a quote from the incident note with its citation. The backup example shows the opposite limit: a recorded schedule with an `unknown` reason.

## Retrieval at 10,000 records

On the same 10,000 synthetic decisions, the median time for a full question fell from **35.50 seconds to 2.49 milliseconds**. The new p95 was **3.71 ms**. These were 32 warm `contextualize` calls over local MCP on a Ryzen 9 7900X, including the evidence returned to the client but excluding startup and LLM generation.

| What the agent asked | Before | Now |
| --- | ---: | ---: |
| Full question with topic keywords: intended decision ranked first | 22/32 | 32/32 |
| Paraphrase with no shared keywords: intended decision in the first eight | 5/32 | 25/32 |

The old search could skip the right decision above 512 records. The default now scores every eligible vector in bounded pages. That fixes the cutoff, not every miss: all 12 unrelated queries also returned suggestions. Use the results to check a decision, not to fill every prompt automatically.

[Measurements, sample data and limits](rust/PERFORMANCE.md#local-retrieval-benchmark) · [Results from 100 to 10,000 records](https://doesntdev.github.io/hexmem/#benchmarks)

## Set up local agents

The guided installer is part of the Rust executable. With Git, current stable Rust and a native C/C++ toolchain, start from a fresh checkout:

```sh
git clone https://github.com/doesntdev/hexmem.git
cd hexmem
```

From the repository root:

```sh
cargo run --release --locked --manifest-path rust/Cargo.toml --bin hexmem -- setup
```

Select one or more clients with **Space**, continue with **Enter**, then review the files before applying. For numbered prompts add `--plain` after `setup`; for a read-only inventory add `--dry-run`. Existing registrations default to **Keep**. A profile-wide connection can see its own records across projects, not another selected agent’s store. Local records are plaintext; excerpts can reach the agent’s model provider.

- **Hermes** — choose individual profiles. **Codex CLI** and **OpenCode** — configure only their user directories. The installer includes skills, references and a short operating rule.
- **Claude Code** — approve the generated local plugin using the commands shown at the end. **Manual imports** — Cursor, Gemini CLI, VS Code / Copilot, OpenClaw, Claude Desktop and generic MCP get individual read-only connection files and guidance. Neither route is labeled connected just because files exist.
- **Saving** — choose read-only, save on request where supported, or automatic saving of confirmed non-sensitive decisions. New writers start read-only. Load the client’s tools, verify its controls and guidance, close its sessions, then return to **Finish setup**. No transcript collection.

Use the printed executable path for `setup`, `doctor` and `uninstall`. The last disconnects selected managed clients and keeps stored memories. See the [installation guide](rust/README.md#guided-setup) for details.

**Already using v3?** Close old clients and back up your store and configuration. Run the updated wizard and select **Repair or update** for each managed connection. For a manually configured server, [change its executable, not its store](rust/README.md#upgrading-an-existing-v3-connection). Do not run `init` again. The retrieval fix reuses existing Blink vectors and does not enable automatic prompt injection.

The [quickstart](https://doesntdev.github.io/hexmem/#quickstart) shows the source path until a [signed native installer](tools/install/RELEASE.md) is available for your platform.

## Run v3 locally

**`3.0.0-dev.2` is a development build for trusted hosts.** The Rust engine lives in [`rust/`](rust/). The TypeScript/PostgreSQL project at the repository root is [v2](README-v2.md), not a prerequisite or an upgrade path. Start with a new directory and non-sensitive data. Records are plaintext.

From the repository root, with a recent stable Rust toolchain and Cargo’s bin directory on your `PATH`:

```sh
cargo install --locked --path rust --bin hexmem
hexmem --version
hexmem model-info
```

Create the local writer grant **once** in a fresh directory. If `hexmem-demo` already exists, use a new path in both blocks below:

```sh
root="$HOME/.local/share/hexmem-demo"
test ! -e "$root" && hexmem --root "$root" --scope demo init
```

Save a decision, then ask for it in a separate process. No database server, model download, or cloud account is needed.

```sh
hm() {
  hexmem --root "$HOME/.local/share/hexmem-demo" \
    --scope demo "$@"
}
hm remember <<'JSON'
{
  "key": "payments-47",
  "statement": "Check the payment status before retrying a timeout.",
  "origin": "incident-47.md",
  "source": "Checkout incident #47\nThe first request timed out at checkout.\nThe bank had already charged the card. Our retry charged it a second time.\nCheck the payment status before retrying a timeout.",
  "quote": "The bank had already charged the card. Our retry charged it a second time.",
  "aliases": [
    "payment retries",
    "timed-out payment"
  ]
}
JSON
echo '{"query":"How do we avoid double billing?"}' | hm search
echo '{"query":"How do we avoid double billing?"}' | hm contextualize
```

In this fresh store, `search` returns an empty `hits` list. `contextualize` finds the payment decision. Read `matches[0].decision.reason` for the quote and citation. `semantic: ready` means the index is available, not that the top result is correct. See [index coverage](rust/README.md#local-search-source-capture-and-host-events) and [model selection](rust/README.md#model-selection-and-upgrades), or run `hm tools` for the full schemas.

## Connect an agent

Use the installed binary as a stdio MCP server. Supply absolute paths and the initialized scope in your client’s configuration. Launch one `mcp` server per directory, **instead of** using the CLI on that directory at the same time. Linux Hermes clients can use [the profile-bound transport](rust/README.md#native-hermes-tool-access-linux) for concurrent sessions.

```json
{
  "mcpServers": {
    "hexmem": {
      "command": "/absolute/path/to/hexmem",
      "args": ["--root", "/absolute/path/to/hexmem-demo", "--scope", "demo", "mcp"]
    }
  }
}
```

### Give the agent its instructions

Add the [agent kit](rust/agents/README.md) to the project where the agent works. Merge the short [project rule](rust/agents/project/AGENTS.md) into its active instructions and copy both skill directories from `rust/agents/project/.agents/skills/`.

- `hexmem-recall` checks earlier decisions and their sources before an agent asks you to repeat yourself or reverses a choice.
- `hexmem-remember` saves an authorized decision with its reason, or corrects the existing record without losing its history.

The kit includes a [two-session walkthrough](rust/agents/README.md#try-two-sessions) and an [optional policy for confirmed decisions](rust/agents/README.md#choose-what-may-be-saved). Connecting alone does **not** record conversations. `cargo install` installs the binary only.

## Inside the engine

- **Look up a decision** by alias or ID, use `search` for keywords, or `contextualize` to find related statements even when the wording changes. [Turso and VecStore are replaceable adapters](rust/README.md#embedded-adapter-boundaries).
- **Build context on demand.** Retrieve supporting and opposing records, distinguish leads from quoted reasons, and inspect the saved source. A recorded explanation is [not proof that the decision worked](rust/README.md#claims-and-checks).
- **Keep a history.** Revise a decision without rewriting its prior evidence. Read [history and withdrawal semantics](rust/README.md#history-withdrawal-and-offline-transfer) before using `forget`.

See the [restart example in Rust](rust/tests/agent_restart.rs), [retrieval results and methodology](rust/PERFORMANCE.md), [AGPL-3.0-only license](LICENSE) and [MIT notices for Blink and Model2Vec](rust/models/blink-8M-int8/NOTICE.txt).
