[![HexMem. Your agent remembers why.](site/cover.png)](https://doesntdev.github.io/hexmem/)

# HexMem, preserve understanding.

HexMem is local-first memory for AI agents. Save a decision with the words that explain it. A new session can recover the decision, check the original passage, and see what changed without replaying the conversation.

**[Try the interactive demo](https://doesntdev.github.io/hexmem/#demo)** · [Rust guide](rust/README.md) · [Connect an MCP client](rust/README.md#attach-an-agent) · [Agent skills](rust/agents/README.md) · [Hermes on Linux](rust/README.md#native-hermes-tool-access-linux)

## What survives a new chat?

In the [example project](https://doesntdev.github.io/hexmem/#demo), a new agent asks: *Can we remove the CSV export?*

- **Decision:** Keep the CSV export alongside the new API.
- **Recorded reason:** “The payroll team imports that file every Friday. Their system cannot read the API yet.”
- **Source:** `rollout-notes.md`, revision 1, UTF-8 bytes `[55, 141)`. `inspect` reopens the cited passage and checks it against the saved source.

The demo replays real v3 tool calls against fictional notes, written in one MCP process and retrieved in another. Try the backup question, too. The schedule is on file, but its reason is `unknown`.

## Set up local agents

The guided installer is part of the Rust executable. In this checkout, with stable Rust, start it from the repository root:

```sh
cargo run --release --locked --manifest-path rust/Cargo.toml --bin hexmem -- setup
```

Select one or more clients with **Space**, continue with **Enter**, then review the files before applying. For numbered prompts add `--plain` after `setup`; for a read-only inventory add `--dry-run`. Existing registrations default to **Keep**. A profile-wide connection can see its own records across projects, not another selected agent’s store. Local records are plaintext; excerpts can reach the agent’s model provider.

- **Hermes** — choose individual profiles. **Codex CLI** and **OpenCode** — configure only their user directories. The installer includes skills, references and a short operating rule.
- **Claude Code** — approve the generated local plugin using the commands shown at the end. **Manual imports** — Cursor, Gemini CLI, VS Code / Copilot, OpenClaw, Claude Desktop and generic MCP get individual read-only connection files and guidance. Neither route is labeled connected just because files exist.
- **Saving** — choose read-only, save on request where supported, or automatic saving of confirmed non-sensitive decisions. New writers start read-only. Load the client’s tools, verify its controls and guidance, close its sessions, then return to **Finish setup**. No transcript collection.

Use the printed executable path for `setup`, `doctor` and `uninstall`. The last disconnects selected managed clients and keeps stored memories. See the [installation guide](rust/README.md#guided-setup) for details.

The [download page](https://doesntdev.github.io/hexmem/#quickstart) offers one-paste commands only for a [signed and qualified release](tools/install/RELEASE.md). A source checkout is not proof of a published binary. Use the source command above until the relevant download is available.

## Run v3 locally

**`3.0.0-dev.2` is a development build for trusted hosts.** The Rust engine lives in [`rust/`](rust/). The TypeScript/PostgreSQL project at the repository root is [v2](README-v2.md), not a prerequisite or an upgrade path. Start with a new directory and non-sensitive data. Records are plaintext.

From the repository root, with a recent stable Rust toolchain and Cargo’s bin directory on your `PATH`:

```sh
cargo install --locked --path rust --bin hexmem
hexmem --version
```

Create the local writer grant **once** in a fresh directory:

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
  "key": "exports-1",
  "statement": "Keep the CSV export.",
  "origin": "rollout.md",
  "source": "Payroll imports the CSV every Friday.",
  "quote": "Payroll imports the CSV every Friday."
}
JSON
echo '{"query":"Why keep CSV?"}' | hm contextualize
```

Read `matches[0].decision.reason` for the quote and citation. `contextualize` combines keywords with [Blink-8M INT8](rust/models/blink-8M-int8/NOTICE.txt) running on your CPU. The model is built into the executable. `semantic: ready` means the index is available, not that the top result is correct. Use `hm tools` for the full schemas.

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

See the [restart example in Rust](rust/tests/agent_restart.rs), [retrieval measurement criteria](rust/PERFORMANCE.md), and [AGPL-3.0-only license](LICENSE).
