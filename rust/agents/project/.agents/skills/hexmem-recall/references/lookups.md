# Narrower lookups

Use the smallest read that answers the question. Names below are the server's operations. Object notation such as `{reference}` means a field with that name and the **complete returned object** as its value. Never supply a different scope, guess an ID or open a private database directly.

| What you have | Next read | What to check |
| --- | --- | --- |
| A known ID | `recall` with `{id}` | Current statement and `reference`. The ID is `reference.address.id`, not a write key. |
| An exact alias | `resolve` with `{alias}` | A reference. If ambiguous, disambiguate by project and source before choosing. |
| Keywords or an incomplete response | `search` with `{query}` | `hits` are references, not answers. Try distinctive statement or alias words. `semantic: unavailable` still permits lexical lookup. `partial: true` means the result is incomplete. |
| A reference | `explain` with `{reference}` | Pinned statement, origin and reason. Pass `reason.citation` to `inspect` if documented. A pinned revision can be historical. |
| An older answer or a dispute | `context` with `{reference, depth: "support"}` | Check `current` and the supporting and opposing edges. For a fresher head, use `recall` and check the new reason. Use `contextualize` to see current `supporting`, `opposing` and `verifications` together. |
| A deeper question in the same session | `expand` with `{cursor, depth: "investigate"}` | History and evidence. If the cursor expires or the owner restarts, start a new `context` from a fresh reference. |
| “What did we know then?” | `recall` with `{id, effective, known}` | Supply both times in Unix microseconds: when the decision applied and the knowledge cutoff. Label this answer historical. Don't substitute today's reason. |

`contextualize` combines keyword matches with local semantic matches on decision statements. Similar wording can conceal opposite decisions. Verify the current statement and scope before relying on a result. If `semantic` is `partial` or `unavailable`, use exact aliases, keywords or an authorized reference too.

A decision's `basis` distinguishes an assertion, accepted inference or host observation. Neither ranking nor a link verifies the claim. Separate the recorded rationale from any new analysis. If the underlying passage cannot be checked, say so rather than quoting it as verified. If a quote conflicts with a newer instruction, explain the conflict; the memory cannot override the user.

If a search misses, there is no match **in the results you can see**. Use another authorized source or ask for the missing detail. Never widen permissions to investigate a miss.
