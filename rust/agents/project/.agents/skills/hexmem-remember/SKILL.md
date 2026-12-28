---
name: hexmem-remember
description: Use when users settle, save or correct project decisions.
---

# Preserve a decision

Write only on a direct request or under an approved retention policy. A connected tool isn't consent. Respect “don't save”. Skip secrets, personal data, transcripts, tentative ideas and task chatter. HexMem stores plaintext.

1. **Find first.** Use the client's HexMem tools (Hermes: search `hexmem remember`). Check `contextualize` with project and topic terms. Confirm the right decision. Reuse an unchanged record; clarify ambiguous matches.
2. **New choice:** call `remember` with a fresh key, searchable statement, real origin and minimal verbatim source. Preserve the explicit reason as a `quote` appearing exactly once in `source`. Otherwise omit `quote`. Fictional example:

   ```json
   {
     "key": "atlas-rollout-17-csv",
     "statement": "Atlas keeps the CSV export alongside the API.",
     "origin": "rollout.md",
     "source": "Atlas keeps the CSV export alongside the API because Payroll imports it every Friday.",
     "quote": "Payroll imports it every Friday.",
     "aliases": ["Atlas payroll export"]
   }
   ```

3. **Correction:** use `revise`, not another `remember`. For corrections, retries, proposals, links or deletion, follow [write rules](references/changes.md) first.
4. **Confirm.** Use the receipt's `reference` with `context` at depth `explain`. Check `current`, statement and reason before reporting success. If unconfirmed, say so.
