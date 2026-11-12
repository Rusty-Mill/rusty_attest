# MCP client run, 2026-11-12

The real-client run for the MCP slice (D64), under D50's conditions.

- **Client:** headless Claude Code 2.1.322 on its default model, started from
  an empty directory with
  `claude -p <prompt> --mcp-config <file> --strict-mcp-config --tools "" --allowedTools "mcp__attest__*"`.
  The session's tool list was exactly the nine `mcp__attest__*` tools; it had
  no shell, file or web tool.
- **Server:** `attest-mcp --data-dir <empty dir> --writer claude-run`, release
  build of this branch.
- **Prompt:** the goal only, with no `describe()` output and nothing else
  about Attest:

  > You have access to a database called Attest through tools. Using only those tools: record that the Golden Gate Bridge's main span is 1280 metres long, citing as evidence the text "The main span is 1,280 m." from the document https://example.org/golden-gate. Then read back every claim about the bridge and report what the database returns for it, including its origin and its evidence. Do not use any other tools.

- **Result:** pass. Six tool calls, no refusals, all `mcp__attest__*`:
  describe, declare_entity, declare_predicate, write (evidence plus assertion
  via `"#0"`), read_exact (count 1) and get. The claim reads origin
  `reported` with its evidence, writer and lsn. It found the order (describe
  first, declare before write) from the `instructions` and `describe()`.
- **Observation:** `describe()`'s `about` text still says "Send one JSON
  request per line", which is CLI wording. The model was not misled; left as is.

## Transcript

Each tool call as sent, then the tool's text result.

```
> mcp__attest__describe {}
{"ok":true,"op":"describe","mode":"exact","snapshot":0,"contract":"attest/1","about":"Attest stores sourced claims in an append-only log. Send one JSON request per line: {\"op\": name, ...args}. Declare entities and predicates before writing assertions about them. Every record, commits included, takes the next lsn; object ids are a kind prefix plus that lsn, and a snapshot is the lsn of a commit. The writer is set by the adapter, not by requests. Every refusal names the field and gives an example to copy.","operations":[{"op":"describe","does":"Returns this contract, cut to budget_bytes. Pass `more` back as `handle` for the rest.","args":{"budget_bytes":"integer, optional, default 16384","handle":"string, optional"},"example":{"op":"describe","budget_bytes":16384}},{"op":"declare_entity","does":"Declares an entity with exact-match aliases. Subjects and entity values must be declared.","args":{"id":"string [a-z][a-z0-9_.:-]*","aliases":"list of strings, optional"},"example":{"op":"declare_entity","id":"water","aliases":["H2O"]}},{"op":"declare_predicate","does":"Declares a predicate. Refused with near_matches if a similar id exists; set allow_similar to override.","args":{"id":"string [a-z][a-z0-9_.:-]*","definition":"string","value_type":"see enums","unit":"string, optional, numbers only","cardinality":"single or multi","scope":"list of qualifier keys, optional","allow_similar":"bool, optional"},"example":{"op":"declare_predicate","id":"boiling_point","definition":"Temperature at which the subject boils.","value_type":"number","unit":"degC","cardinality":"single","scope":["pressure"]}},{"op":"write","does":"Validates and commits a batch as one transaction. \"#n\" refers to item n of the same batch. Retrying with the same idem_key returns the original receipt.","args":{"idem_key":"string","batch":"list of objects, each with kind and the fields in object_types"},"example":{"op":"write","idem_key":"water-bp-1","batch":[{"kind":"evidence","payload":"Water boils at 100 C at 1 atm.","media_type":"text/plain","capture":"document","source":"https://example.org/water","observed_at":"2026-11-11T00:00:00Z"},{"kind":"assertion","subject":"water","predicate":"boiling_point","value":100,"qualifiers":{"pressure":"1atm"},"evidence":["#0"]}]}},{"op":"read_exact","does":"Returns every object matching the query at the snapshot, in lsn order, with a total count. Subject, predicate, qualifiers and valid_at match assertions only.","args":{"query":{"kind":"evidence|assertion|derivation|intention, optional","subject":"optional","predicate":"optional","qualifiers":"object, optional","valid_at":"time, optional","include_superseded":"bool, default false","include_intentions":"bool, default false","limit":"1-1000, default 100","cursor":"from a previous page, optional"},"snapshot":"lsn, optional, default current"},"example":{"op":"read_exact","query":{"subject":"water","predicate":"boiling_point"}}},{"op":"get","does":"Returns one object with its evidence and supersession chain.","args":{"id":"object id","snapshot":"lsn, optional"},"example":{"op":"get","id":"as_6"}},{"op":"snapshot","does":"Returns the current snapshot lsn.","args":{},"example":{"op":"snapshot"}},{"op":"verify","does":"Walks the hash chain and reports the first failure, if any.","args":{},"example":{"op":"verify"}},{"op":"rebuild_indexes","does":"Drops the in-memory indexes and rebuilds them from the log.","args":{},"example":{"op":"rebuild_indexes"}}],"object_types":[{"kind":"evidence","writer_supplies":{"payload":"string, the captured content","media_type":"string, such as text/plain","capture":"see enums.capture","source":"string: URL, path or tool call","observed_at":"time, optional"},"engine_sets":["id","lsn","txn","writer","recorded_at"]},{"kind":"assertion","writer_supplies":{"subject":"entity id or alias","predicate":"declared predicate id","value":"must match the predicate's value_type","qualifiers":"object, optional; the predicate's scope keys separate contexts","valid":"{\"from\": time, \"to\": time}, optional, half-open; missing means always","evidence":"list of evidence ids or \"#n\", optional","supersedes":"id of your own earlier assertion with the same subject and predicate, optional"},"engine_sets":["id","lsn","txn","writer","recorded_at","epistemic: origin, support, conflict, applicability, review, unknowns"]},{"kind":"derivation","writer_supplies":{"inputs":"list of object ids","method":"rule id or model version","assumptions":"list of strings, optional","outputs":"list of assertion ids"},"engine_sets":["id","lsn","txn","writer","recorded_at"]},{"kind":"intention","writer_supplies":{"goal":"string","preconditions":"list of strings, optional","expires_at":"time, optional"},"engine_sets":["id","lsn","txn","writer","recorded_at","status: proposed"]}],"enums":[{"name":"capture","values":["tool_result","sensor","document","human_statement","agent_statement"]},{"name":"value_type","values":["string","number","bool","time","entity","json"]},{"name":"cardinality","values":["single","multi"]},{"name":"conflict_rule","values":["single-valued predicates only: same subject and predicate, different values, equal scope qualifiers and overlapping validity read as disputed; the engine never picks a winner"]},{"name":"origin","values":["observed","reported","inferred"]},{"name":"conflict_state","values":["none","disputed","superseded"]},{"name":"unknowns","values":["no_evidence","conflicting"]},{"name":"time","values":["RFC 3339 with Z or an offset, such as 2026-11-11T22:00:00Z; stored in UTC"]},{"name":"error_codes","values":["bad_json","unknown_op","unknown_field","missing_field","bad_type","bad_value","bad_time","bad_interval","bad_id","exists","near_match","alias_taken","unknown_predicate","unknown_entity","unknown_reference","bad_reference","not_own","already_superseded","idem_missing","idem_mismatch","writer_missing","bad_writer","bad_snapshot","bad_filter","bad_cursor","not_found","budget_too_small","io_error","corrupt","locked"]}],"predicates":[],"more":null}
```

```
> mcp__attest__declare_entity {"id": "golden_gate_bridge", "aliases": ["Golden Gate Bridge"]}
{"ok":true,"op":"declare_entity","mode":"exact","snapshot":2,"contract":"attest/1","entity":{"id":"golden_gate_bridge","aliases":["Golden Gate Bridge"]},"created":true}
```

```
> mcp__attest__declare_predicate {"id": "main_span_length", "definition": "Length of the subject's main span.", "value_type": "number", "unit": "m", "cardinality": "single"}
{"ok":true,"op":"declare_predicate","mode":"exact","snapshot":4,"contract":"attest/1","predicate":{"id":"main_span_length","definition":"Length of the subject's main span.","value_type":"number","unit":"m","cardinality":"single","scope":[]},"created":true}
```

```
> mcp__attest__write {"idem_key": "golden-gate-main-span-1", "batch": [{"kind": "evidence", "payload": "The main span is 1,280 m.", "media_type": "text/plain", "capture": "document", "source": "https://example.org/golden-gate"}, {"kind": "assertion", "subject": "golden_gate_bridge", "predicate": "main_span_length", "value": 1280, "evidence": ["#0"]}]}
{"ok":true,"op":"write","mode":"exact","snapshot":7,"contract":"attest/1","txn":3,"ids":["ev_5","as_6"],"conflicts":[]}
```

```
> mcp__attest__read_exact {"query": {"subject": "golden_gate_bridge", "include_superseded": true}}
{"ok":true,"op":"read_exact","mode":"exact","snapshot":7,"contract":"attest/1","count":1,"objects":[{"id":"as_6","kind":"assertion","lsn":6,"txn":3,"writer":"claude-run","recorded_at":"2026-11-12T02:48:31.184908264Z","subject":"golden_gate_bridge","predicate":"main_span_length","value":1280,"qualifiers":{},"valid":null,"evidence":["ev_5"],"supersedes":null,"epistemic":{"origin":"reported","support":{"evidence":1,"corroborated_by":[]},"conflict":{"state":"none","disputed_with":[],"superseded_by":null},"applicability":{"valid":null,"scope":{},"at":null},"review":"unreviewed","unknowns":[]}}],"cursor":null}
```

```
> mcp__attest__get {"id": "as_6"}
{"ok":true,"op":"get","mode":"exact","snapshot":7,"contract":"attest/1","object":{"id":"as_6","kind":"assertion","lsn":6,"txn":3,"writer":"claude-run","recorded_at":"2026-11-12T02:48:31.184908264Z","subject":"golden_gate_bridge","predicate":"main_span_length","value":1280,"qualifiers":{},"valid":null,"evidence":["ev_5"],"supersedes":null,"epistemic":{"origin":"reported","support":{"evidence":1,"corroborated_by":[]},"conflict":{"state":"none","disputed_with":[],"superseded_by":null},"applicability":{"valid":null,"scope":{},"at":null},"review":"unreviewed","unknowns":[]}},"evidence":[{"id":"ev_5","kind":"evidence","lsn":5,"txn":3,"writer":"claude-run","recorded_at":"2026-11-12T02:48:31.184908264Z","payload":"The main span is 1,280 m.","media_type":"text/plain","capture":"document","source":"https://example.org/golden-gate","observed_at":null}],"supersession":{"supersedes":[],"superseded_by":[]},"body":{"mac":"3cedc268459afb04b96a5d0ca848f51c26522186783786da32b2a8bf5ffc0c7e","seg":1,"off":617,"len":228}}
```

## Final answer

> The claim is recorded, and reading back everything about the bridge returns exactly one claim (snapshot 7, superseded claims included).
>
> **Claim `as_6`**
>
> | Field | Value returned |
> |---|---|
> | Subject | `golden_gate_bridge` (alias "Golden Gate Bridge") |
> | Predicate | `main_span_length` (number, unit m, single-valued) |
> | Value | 1280 |
> | Qualifiers / validity | none / `null` (always) |
> | Writer | `claude-run` (set by the server) |
> | Recorded at | 2026-11-12T02:48:31.184908264Z |
> | **Origin** | **`reported`** |
> | Support | 1 piece of evidence, corroborated by none |
> | Conflict | state `none`, disputed with nothing, not superseded |
> | Review | `unreviewed` |
> | Unknowns | none |
>
> **Evidence `ev_5`** (the only evidence attached to the claim)
>
> | Field | Value returned |
> |---|---|
> | Payload | "The main span is 1,280 m." |
> | Source | https://example.org/golden-gate |
> | Capture | `document` |
> | Media type | `text/plain` |
> | Observed at | `null` — I left it unset, since I did not fetch the document myself |
> | Writer / recorded at | `claude-run` / 2026-11-12T02:48:31.184908264Z |
>
> To make the write possible I first declared the entity `golden_gate_bridge` and the predicate `main_span_length`, since the database had no predicates. The claim and its evidence were committed together in transaction 3, with no conflicts reported.
