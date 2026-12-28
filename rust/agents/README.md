# Give an agent HexMem

A connected server gives an agent tools. This kit tells it **when** to use them. The question “Can we drop the CSV now?” should trigger a lookup, even in a new chat that never mentions memory.

## Connect once

**Guided path:** run `hexmem setup` with the v3 executable to select local clients, review their scopes and install the appropriate workflows together. See [guided setup](../README.md#guided-setup). The manual instructions below are an alternative; do not install a second copy on top of a managed connection.

Use an existing, approved HexMem v3 MCP connection. If there isn't one, follow the [v3 connection guide](https://github.com/doesntdev/hexmem/blob/main/rust/README.md#attach-an-agent) or [Hermes on Linux](https://github.com/doesntdev/hexmem/blob/main/rust/README.md#native-hermes-tool-access-linux) first. The v3 executable includes the offline Blink encoder. The kit needs no API key, separate model download or background service. `cargo install` installs the executable, **not** client instructions or skills.

Check the intended audience before connecting. A project folder does not isolate its data: sessions using the same profile and scope may see each other's records. Use separate host-provisioned stores for separate trust boundaries. Restrict operations in the client; instructions are not access control.

## Add to one project

1. Read [the project instructions](project/AGENTS.md). Merge the section **once** into the project's active instructions. If none exist and the client reads `AGENTS.md`, copy that file to the project root. Keep existing rules intact.
2. Copy the complete [hexmem-recall](project/.agents/skills/hexmem-recall/SKILL.md) and [hexmem-remember](project/.agents/skills/hexmem-remember/SKILL.md) directories, including `references/`, from `project/.agents/skills/` into the project's `.agents/skills/` or the client's documented skill directory. Check for name collisions first. `.agents` may be hidden in your file browser.
3. Enable discovery as described below, then start a fresh session with the same connection and scope. Use the client's live catalog; names like `mcp__hexmem__contextualize` are client-specific.

**Hermes, one checkout:** If `.hermes.md`, `HERMES.md` or `AGENTS.override.md` takes priority, merge into the effective file instead. From the target Git checkout, review *all* repository skills before running `hermes skills trust` for the intended profile. This trusts the whole checkout, not just HexMem. For an already trusted project, no new trust grant is needed.

**Hermes, one profile instead:** To reuse the skills across projects without trusting a checkout, copy just the two reviewed skill folders into the `skills/` directory beside the config shown by `hermes -p NAME config path`. Use the project's active instructions for its policy. Do not copy a database or another profile's settings. In either setup, run `hermes -p NAME skills list --source all --enabled-only` in the target project. Confirm both names and the intended source: project skills shadow profile copies. Replace `NAME` with the selected profile.

**Other clients:** If the client only supports a standing prompt, paste the project instructions there. They work without a skill loader. For more detail, attach the two `SKILL.md` files and their references as client documentation. If the client has skills but doesn't read `AGENTS.md`, put the short section in its project rules.

## Choose what may be saved

The default is recall plus writes on request, unless an owner-approved policy already applies. To let the agent preserve decisions without a separate “remember this”, an owner can add this narrow policy to the active instructions for an approved project:

> Before handoff, save or update final project decisions the user explicitly confirmed, including their stated reasons. No separate save request is needed for those decisions. Keep only the smallest non-sensitive excerpt authorized for this scope. Exclude personal data, credentials, drafts and conversations. Respect requests not to save. This permission does not cover bulk capture or deletion.

This is a rule for the agent, **not** automatic transcript collection. HexMem stores plaintext. For read-only use, omit the write skill, remove the write rule and disable write tools in the host.

## Try two sessions

Use a disposable scope, not a real project. The following is a fictional example.

1. **New decision:** “Remember this Atlas decision from rollout.md: Atlas keeps the CSV export alongside the API because Payroll imports it every Friday.” Check for a `remember` receipt and a read of its current revision.
2. **Fresh chat, same scope:** “We're moving Atlas to the API. Can we drop the payroll CSV now?” Look for `contextualize` and `inspect`. The answer should cite the Friday dependency and `rollout.md`, not assume Payroll has migrated.
3. **Correction in that chat:** “Update the Atlas decision: retire the payroll CSV. No reason was recorded.” Expect `revise` on the same ID. Ask “Why did Atlas retire CSV?” The current record should give an unknown reason, not the old rationale.

If the second chat asks you to repeat the decision, check for the active instruction, skill discovery and actual tool calls separately. No tool call indicates a routing problem; a call with no match warrants checking scope, successful save and keywords. Check `contextualize.semantic` for `ready`, `partial` or `unavailable`. If a recent write is missing, check its `index_status` and use `recall` or `search` rather than saving it twice.

For a [worked example with no matching keywords](https://github.com/doesntdev/hexmem#run-v3-locally), ask “How do we avoid double billing?” after saving the payment retry rule. Compare `search` (words in statements and aliases) with `contextualize` (words and meaning). Check that the returned quote comes from the incident report, not the embedding model.

To detach, remove just this section, the optional policy and the two skill directories you added. Revoke project trust only if you granted it solely for this kit. Removing instructions does not erase records or disconnect MCP.
