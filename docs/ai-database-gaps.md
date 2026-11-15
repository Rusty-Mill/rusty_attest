# Attest as a database for AI: gap list

Non-binding note, 2026-11-15. It changes no spec text and proposes no kernel change.
Goal (D75, restating QA § Intent and D58, D69, D74): agents write and read facts with
provenance through `attest-mcp`. `docs/SPEC.md` stays the binding text; each Deferred
item returns only when Nano confirms its trigger (D5, D22).

No Deferred trigger has fired as of 2026-11-15: the store has one writer (`nano`) on one
local Windows disk, holding measurement and eval records (D69 to D74).

| Gap | Status | Covered by | Deferred row | Trigger |
| --- | --- | --- | --- | --- |
| a. Autonomous agent writes | Partly | MCP adapter (D58-D61); engine sets epistemic fields (D16, D39); auto-record (D72) covers D70 predicates only | Capabilities, authenticated writers, trust tiers | Not fired: no second principal |
| b. Reads from another session, machine or the cloud | Gap | None. Cloud sessions have no store (D71); network mounts untested (D46, D69) | None | No row, so nothing to fire |
| c. Multi-writer conflicts | Served by design | Disputes flag, engine picks no winner (D17); supersede is same-writer only (D38, D53) | Refutation, review; leases, subscriptions | Not fired |
| d. Reads that fit a context window | Gap, deferred | None | Context mode, budgets, manifest | Not fired (D58 left it out) |
| e. Retrieval beyond exact reads | Gap, deferred | None | Lexical and vector indexes | Not fired |
| f. `agent_statement` vs observed | Served | Origin from capture method (D39); capture rule (D74) | Writer trust tiers, quarantine | Not fired |
| g. Convention for general facts | Partly | `docs/measurements.md`, `docs/evals.md` | None (D69 set it aside) | Documentation gap only |
| h. Agent identity vs writer string | Gap | One server config is one writer, so corroboration and supersede count several agents as one (D19, D39, D59) | Authenticated writers | Not fired |
| i. Finding a subject without its id | Gap, deferred | Exact alias lookup only | Lexical and vector indexes | Not fired |
| j. Removing data, distrusting a source | Deferred | None | Deletion by compaction; quarantine | Not fired |

Not gaps: disputes needing a winner (deliberate, D17); discoverability for a model
(`describe()`, MCP `instructions`, cold-start runs D51, D55, D66). Out of scope:
a model in the kernel (D9), crates.io naming (Q12), governance files (Q11).

## Needs an owner decision before any trigger is declared

Two items have no Deferred row: shared-store access (b) and an agent-versus-writer
identity convention (h). Q16 asks whether a second agent or session writing, or a reader
on another machine or in the cloud, counts as the trigger for leases, authenticated
writers or a shared-store design. Until Nano answers, treat no trigger as fired.
