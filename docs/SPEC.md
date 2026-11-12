# Attest 2.0 Build Spec

Status: binding for the first build. Dated 2026-11-10.

Attest 2.0 specifies one thing to build: a single-node kernel that stores
sourced claims in plain append-only files and answers exact reads. It replaces
concept versions 1.0 to 1.3 as the binding text; anything from them not
restated here is deferred.

## Scope

The kernel contains no model, no vector index and no ranker.

| In the kernel | Waits |
| --- | --- |
| Append-only log with a hash chain | Context mode, token budgets, the omissions manifest |
| Four object types and the predicate catalog | Lexical, vector and graph indexes |
| Idempotent, validated writes | Leases, subscriptions, dependency invalidation |
| The rule-based conflict flag | Capabilities, namespaces, deletion |
| Exact reads at a snapshot | Consolidation, ranking, decay, staging |
| `describe()` and self-describing refusals | Distribution |
| An MCP adapter (second slice, D58) | |

The client is a model, so every request and response is JSON. There are two
adapters on the same contract: a command-line program that reads requests on
standard input, and an MCP stdio server that exposes each operation as a tool
(the second slice, added 2026-11-12 under D58).

## Write path

```mermaid
flowchart LR
    R[Request<br/>JSON, idem key] --> V[Validate<br/>types, refs]
    V -->|fails| X[Refused<br/>nothing written]
    V --> C[Conflict rule<br/>flags only]
    C --> B[Append bodies<br/>sync to disk]
    B --> K[Commit<br/>envelopes, sync]
    K -->|durable| I[Index update<br/>in memory]
    I --> T[Receipt<br/>ids, conflicts]
```

A write that fails validation leaves no trace. One that passes is acknowledged
only after its commit record reaches disk.

## Rulings

Concept version 1.3 disagreed with itself in places. These rulings settle each
point for the kernel.

| Question | Ruling |
| --- | --- |
| One epistemic status or five dimensions? | Five dimensions. The kernel computes Origin, Support, Conflict and Applicability. Review exists as a field fixed at unreviewed. |
| Who sets the epistemic fields? | The engine, always. A writer supplies none of them. |
| How is Origin decided? | From the capture method of the cited evidence: a tool result or sensor reading is observed, a document or statement is reported, no evidence is inferred. |
| Two times or four? | An assertion carries an optional valid interval and an engine-set recorded time. Evidence carries an observed time. Decision time is deferred. |
| Memory tiers? | Out. Promotion returns later, restated in terms of objects. |
| Which conflict states exist? | Disputed, set by rule, and superseded, set when a writer replaces its own assertion. Refuted needs a governed decision and is deferred. |
| Which unknowns can be returned? | Two of the five: no evidence and conflicting. The other three depend on deferred features. |
| Four stages or seven? | This spec is the first build. Later work is the deferred list, not a staged plan. |

## Storage

The store is two families of plain files: an envelope log that is never
rewritten, and body segments that hold the content.

```
<data_dir>/
  log/000001.seg      envelopes, append-only, hash-chained
  bodies/000001.seg   object bodies, append-only
  LOCK                single-writer lock
```

Keeping bodies out of the envelope log is what makes deletion possible later:
a body segment can be compacted without touching the hash chain.

### Envelope record

One JSON object per record, framed as a length, the JSON bytes, then a SHA-256
over the previous record's hash and these bytes.

| Field | Meaning |
| --- | --- |
| `lsn` | Log sequence number, increasing by one. |
| `txn` | Transaction number shared by every record in one write. |
| `kind` | evidence, assertion, derivation, intention, predicate, entity or commit. |
| `id` | Object id, a type prefix plus the lsn, such as `as_1042`. |
| `body` | Keyed hash of the body (HMAC-SHA256 under a per-object random key), plus its segment and offset. The key is stored with the body, so removing the body later also removes the means to confirm a guess. |
| `writer`, `at` | Writer string from the adapter, and the engine's recorded time. |
| `idem` | Idempotency key, on the first record of a transaction. |

### Commit and recovery

1. A write appends its bodies and syncs them, then appends its envelopes
   followed by a commit record, and syncs again.
2. The write is durable when the commit record is synced. Nothing is
   acknowledged before that.
3. On open, the engine verifies the chain from the start. Records after the
   last commit are a torn write and are truncated.
4. A hash mismatch anywhere before the tail is corruption. The engine refuses
   to open and names the lsn.

### Limits

One process writes at a time, enforced by the lock file. Segments roll over at
a configured size. A snapshot is an lsn.

## Objects and catalog

The writer supplies content and references. The engine supplies identity, time
and every epistemic field.

| Object | Writer supplies | Engine sets |
| --- | --- | --- |
| Evidence | Payload bytes, media type, capture method, source locator, observed time | Id, keyed hash, recorded time |
| Assertion | Subject, predicate, value, qualifiers, optional valid interval, evidence references, optional `supersedes` | Id, recorded time, Origin, Support, Conflict, Applicability |
| Derivation | Input references, method (rule id or model version), assumptions, output assertion ids | Id, recorded time |
| Intention | Goal, preconditions, expiry | Id, recorded time, status proposed |

Capture method is one of tool result, sensor, document, human statement or
agent statement. Intentions are stored and readable but are left out of fact
reads unless asked for. Derivations record their inputs; nothing propagates
from them yet.

### Predicates

A predicate must be declared before use.

| Field | Purpose |
| --- | --- |
| `id`, `definition` | Name and a one-line meaning, shown by `describe()`. |
| `value_type` | string, number, bool, time, entity reference or JSON. Checked on write. |
| `unit` | Optional, for numbers. |
| `cardinality` | single or multi. Only single-valued predicates can conflict. |
| `scope` | The qualifier keys that separate one context from another, such as hardware or dataset. |

### Entities

An entity is declared with an id and a list of aliases. Lookup is by exact
alias only; merging two entities is deferred.

## Operations

The kernel has nine operations. Every response states its mode, snapshot and
contract version.

| Operation | What it does |
| --- | --- |
| `describe(budget_bytes)` | Returns the contract version, object types, operation shapes and declared predicates, cut to the byte budget with handles for the rest. |
| `declare_predicate` | Adds a predicate. Refused with near matches if a similar name exists. |
| `declare_entity` | Adds an entity with its aliases. |
| `write(batch, idem_key)` | Validates and commits a batch as one transaction. Returns a receipt with the ids and any conflicts flagged. |
| `read_exact(query, snapshot)` | Returns every matching object at the snapshot, in lsn order, with a count. |
| `get(id, snapshot)` | Returns one object with its evidence and supersession chain. |
| `snapshot()` | Returns the current lsn. |
| `verify()` | Walks the hash chain and reports the first failure, if any. |
| `rebuild_indexes()` | Drops the in-memory indexes and rebuilds them from the log. |

Exact queries filter on kind, subject, predicate, qualifier equality and a
valid-at time. Options include superseded assertions and intentions, both off
by default. Results page with a limit and a cursor. Joins are deferred.

Refusals carry a code, the offending field and a corrected example, so a
client can repair a call from the error alone.

## Write rules

A write is checked, compared against existing claims by one rule, and then
committed whole or not at all.

**Validation.** The predicate and subject must be declared, the value must
match the predicate's type, and every reference must resolve. Any failure
refuses the whole batch.

**The conflict rule.** A new assertion is in dispute with an existing one when
all of these hold:

- They share a subject and a predicate, and the predicate is single-valued.
- Their values differ.
- Their scope qualifiers are equal.
- Their valid intervals overlap. A missing interval means always.
- Neither supersedes the other.

Both assertions then read as disputed, and the receipt lists the other side.
The engine never picks a winner. Dispute is computed from the index on read,
so nothing in the log is changed.

**Support.** Matching assertions with the same value count as corroboration
only when they cite different evidence and come from different writers.

**Idempotency.** The key is scoped to the writer. The same key with the same
request returns the original receipt. The same key with a different request is
refused. Keys are kept for the life of the store in this build.

**Writer identity.** The writer is a string supplied by the adapter, with no
authentication. The trust boundary in this build is the process.

## Indexes and code layout

Every index lives in memory and is rebuilt by scanning the log on open, so
there are no index files to lose.

- Object id to its envelope and body location.
- Subject and predicate to assertion ids.
- Idempotency key to receipt.
- The set of superseded assertions.
- The predicate catalog, and alias to entity.

Checkpointed indexes are deferred until open time is measured and found to be
a problem.

```
rusty_attest/
  crates/attest/        library
    src/domain/         objects, validation, conflict rule, queries (no file I/O)
    src/store/          segments, framing, recovery, hash chain
  crates/attest-cli/    JSON requests on stdin, responses on stdout
  crates/attest-mcp/    MCP stdio server, one tool per operation
  fixtures/             the acceptance-test corpus
```

The domain module depends on a small log trait with two implementations: the
file store, and an in-memory store used by tests.

## Done when

The kernel is finished when these seven tests pass against the fixture corpus.

| Test | Steps | Pass condition |
| --- | --- | --- |
| Provenance | Write evidence and an assertion citing it, then `get` the assertion at a named snapshot. | The result names its evidence, writer and lsn. Origin matches the capture method. |
| Conflict | Write differing values for a single-valued predicate, with overlapping and then non-overlapping scope. Repeat for a multi-valued predicate. | Only the overlapping single-valued pair reads as disputed. Neither is removed. |
| Exact read | Run one query twice at one snapshot, then close and reopen the store and run it again. | All three results are identical in content, order and count. |
| Idempotency | Retry a committed write with the same key, then with the same key and a changed payload. | The first retry returns the original receipt and appends nothing. The second is refused. |
| Recovery | Kill the process mid-write. Separately, flip a byte in the middle of the log. | The torn tail is truncated with no committed data lost. The corrupted log refuses to open and names the lsn. |
| Rebuild | Call `rebuild_indexes()` between two identical queries. | Results match, and `verify()` passes. |
| Cold start | Drive the kernel with a scripted client that uses only what `describe()` and refusals return. | It completes a predicate declaration, a write and an exact read. |

The cold-start test should also be run once by hand with a real model that has
seen nothing but the `describe()` output.

## Deferred

Nothing below is built until its trigger occurs. [Concept version 1.3](concept/v1.3.md)
remains the reference for how each would work.

| Item | Comes back when |
| --- | --- |
| MCP adapter | Triggered 2026-11-12 (D58): built as the second slice. |
| Context mode, budgets, manifest, resolution tiers | The kernel tests pass and a client needs reads that fit a context window. |
| Lexical and vector indexes | Context mode is being built. |
| Dependency invalidation, subscriptions, leases | Two agents write to the same store. |
| Capabilities, namespaces, authenticated writers, writer trust tiers | A second principal uses the store, or a writer's output must be distrusted. |
| Quarantine: an appended claim that withholds another assertion from default reads | A source is found unreliable after its assertions were written. |
| Deletion by body compaction, encryption | The store first holds data that must be removable. |
| Refutation, review, entity merging | A governed decision process exists to drive them. |
| Consolidation worker | Repeated observations are measured to crowd out reads. |
| Tuned ranker, decay, staging, optimised packing | Fixed-order context mode shows a measured quality or latency problem. |
| Checkpointed indexes | Open time exceeds a set threshold. |
| Distribution | Single-node measurements show a hardware limit. |

## Decisions

| Topic | Status |
| --- | --- |
| Name | Decided: Attest, with `rusty_attest` as the repo. The crate name `attest` is taken on crates.io by another project, so publishing would need a new name (D57). |
| Storage | Decided: plain append-only segment files, no embedded engine. |
| Location | Decided: this repo, `Rusty-Mill/rusty_attest`. |
| Language | Decided: Rust. |
| Dependencies | Decided: no external crates. Three first-party crates from `Rusty-Mill/rusty_mill`: `rusty_sha2` (SHA-256 and HMAC), `rusty_serde` (data model, JSON and derive) and `rusty_rand` (OS random bytes). They are git dependencies pinned to one `libs-*` tag, per rusty_mill ADR-0013. Not `rusty_json`, whose default features pull in `serde`. |
| Envelope encoding | Decided: JSON, written with `rusty_serde`. Any tool or model can read the records directly. A binary encoding would be smaller and faster but opaque. |

No decision is open and no assumption remains.

The tag `libs-2026.10.0` contains all three crates and their first-party
dependencies (checked 2026-11-11). One thing is unverified: the crates were
chosen by reading their manifests and public functions, not by building
against them.
