# Attest as a decision log (proposal)

Assessment of whether Attest can hold the Millwright decision log
(`rusty_mill/docs/projects/millwright/DECISIONS.md`). Non-binding until Nano chooses a
role (see Recommendation). Modelling is a `[default]` from `rusty-attest-expert`.

## What the log is today

A markdown table of about 30 rows, 17 KB (about 5k tokens). Columns: `Key | Decision |
Why | Date | Source`. Key is a kebab slug (`board-store`, `M-merge`). Source is a remind-me
id and/or a chat message id with Nano's verbatim words. Rows record only what Nano
stated. Supersession lives in prose: `board-store` supersedes a 2026-10-26 decision,
`project-status-order` overrides `board-improvements-order` for item 2 only,
`e3-x-reconcile` qualifies `audited-repos-this-month`, and `M-merge` carries a
"not in effect until" condition. Git review is the only gate. Cloud sessions read the file.

## Predicate set

Subject: entity `decision:millwright.<key>`, with the bare key as an alias (D37). Project
entity: `project:millwright`. All predicates have empty scope, so two differing values of a
single-valued predicate on one subject dispute (D17).

| Predicate | value_type | cardinality | Carries |
|---|---|---|---|
| `decision.project` | entity | single | Which log; `read_exact` cannot filter by subject prefix (D42) |
| `decision.text` | string | single | Decision column |
| `decision.why` | string | single | Why column |
| `decision.date` | time | single | Date Nano stated (`YYYY-MM-DDT00:00:00Z`), not the import time |
| `decision.status` | string | single | `standing`, `not_in_effect`, `superseded`, `amended` (convention; the kernel cannot check it) |
| `decision.condition` | string | single | `M-merge`'s "not in effect until X" |
| `decision.supersedes` | entity | multi | Whole replacement |
| `decision.overrides` | entity | multi | Partial override; the extent stays in the newer `decision.text` |
| `decision.qualifies` | entity | multi | e.g. `e3-x-reconcile` over `audited-repos-this-month` |
| `decision.answers` | string | multi | Optional question ids (M3, X1, E1) |

No valid intervals: effect conditions are mostly not time-based, and snapshots already
answer "what did the log say at lsn N".

## Supersession

The kernel's `supersedes` (D38) is a writer replacing its own assertion on the same subject
and predicate. Millwright's is decision-to-decision, so it is modelled as multi-valued
relation assertions on the newer decision (`decision.supersedes` etc., value = the older
entity). They are multi-valued, so they never dispute. The old decision's
`decision.status` is replaced with the kernel `supersedes`, by the same writer, after a
read for its current id. No kernel change.

## Evidence and writer

- The verbatim quote is evidence, `capture: human_statement`, `source` = chat message id,
  `observed_at` = when Nano said it.
- The remind-me memory is a second evidence item (`document`, or `agent_statement` if only
  a paraphrase), `source` = `remind-me:mem_...`.
- Origin reads `reported` for either, so "Nano said it" versus "an agent wrote it down"
  lives in the capture value (D39), auditable by query after the write, not refused.
- One writer, `nano`, as D70. A second writer needs authenticated writers or a second
  server registration; neither is warranted (deferred, D19).

## Example (illustrative, `project-status-order`)

```json
{"op":"write","idem_key":"decision:millwright.project-status-order@2026-11-12/v1","batch":[
 {"kind":"evidence","payload":"yes, yes but we should have a category for experiment for projects, like paused, yes","media_type":"text/plain","capture":"human_statement","source":"chat:cmsg_01632CBKCXsWe6RyFWvE9dovRycwt9TE1cvQgCFWcks86E","observed_at":"2026-11-12T18:34:26Z"},
 {"kind":"evidence","payload":"remind-me mem_2a721092564e4e63b8ecc3d2be78ffa8","media_type":"text/plain","capture":"document","source":"remind-me:mem_2a721092564e4e63b8ecc3d2be78ffa8","observed_at":"2026-11-12T18:34:26Z"},
 {"kind":"assertion","subject":"decision:millwright.project-status-order","predicate":"decision.text","value":"Mill Board's project status is its next change after G1 ...","evidence":["#0","#1"]},
 {"kind":"assertion","subject":"decision:millwright.project-status-order","predicate":"decision.overrides","value":"decision:millwright.board-improvements-order","evidence":["#0","#1"]},
 {"kind":"assertion","subject":"decision:millwright.project-status-order","predicate":"decision.status","value":"standing","evidence":["#0"]}]}
```

Declare the subject, project and any entity-typed value first (D37).

## Does size trigger the deferred work (D22)?

No. About 30 rows is roughly 250 records (entity, two evidence items, five or six
assertions each). A few hundred decisions across all projects stays under the 1000-row page
cap (D42), and reads filter by predicate and page by cursor. Context mode, lexical/vector
indexes and consolidation stay deferred; measure read size in the pilot before building
anything. The trigger that could fire is concurrency, not size: Millwright runs many
parallel agent threads, and the store allows one session at a time (D59), so a second
session's call fails `locked`. Cloud sessions have no store (D71), so a record there is
invisible to them.

## Recommendation

**Not yet as the system of record.** The log is single-author and curated, has no
disputes, and git review already gates it. Attest would add a queryable supersession graph
with quotes as evidence, at the cost of cloud visibility and parallel writers.

Options for Nano:
1. **Not yet.** Markdown stays the only record; Attest stays on measurements. (expert's recommendation)
2. **Derived mirror pilot.** One-way import of `DECISIONS.md` into a separate local data
   dir; markdown stays authoritative, nothing reads back.
3. **System of record**, with `DECISIONS.md` generated from Attest. Breaks cloud reads and
   parallel writers; would need a new decision first.

## Pilot plan (option 2 only; nothing imported without Nano's approval)

1. Register a second server: `--data-dir ...\attest\decisions --writer nano` (a separate
   store, so the measurements store and its lock are untouched; one session at a time).
2. Declare the ten predicates and `project:millwright`.
3. Import rows oldest first in one Claude session on the Windows machine, one `write` per
   row, `idem_key` = `decision:millwright.<key>@<date>/v1` (a changed row needs a new
   version suffix, D34). Declare each decision entity first.
4. Map prose supersession to relation assertions; set `M-merge` to `not_in_effect` with its
   `decision.condition`.
5. Check: every row has `decision.text`, `decision.date` and at least one `human_statement`
   evidence; `describe` and `read_exact` sizes (record bytes per row, response size for a
   whole-project read); one supersession traced with `get`.
6. Success: reads fit a context window without new tooling and the model surfaces the
   supersession graph correctly. If not, stop; no kernel work without a D22 trigger.
