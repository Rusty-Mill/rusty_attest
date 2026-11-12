> **Reference only, not binding.** This is the original concept from the first
> design chat with Claude, before versions 1.0 to 1.3. [`docs/SPEC.md`](../SPEC.md)
> is the binding text; [version 1.3](v1.3.md) is the reference for deferred items.
> Converted from `A DBMS Designed Only for AI Models.docx`, which Nano supplied on
> 2026-11-12; the text has not been edited.

# A DBMS Designed Only for AI Models

Nov 10, 2026 · @Nano Hurtz

**An append-only log of sourced claims, queried by intent and token budget rather than a query language.** The design follows from how a model differs from a human or an application as a client.

## The four constraints

1.  **Context is the scarce resource**, not disk or latency. A result set that is correct but 40k tokens long is a failed query.

2.  **Every session starts cold.** The client remembers nothing about the schema, so the database has to explain itself cheaply.

3.  **Writers are fallible.** Models hallucinate, retry, and contradict each other, so writes need sources and must be reversible.

4.  **Models are good at meaning and bad at exact recall.** Addressing should work by meaning, with stable handles for precision.

## The design

- **Data model:** immutable claims of subject, predicate, value, source, writer, confidence and validity time. Nothing is updated, only superseded. "Current truth" is a view computed by a resolution policy.

- **Storage:** the log is the only source of truth. Vector, lexical, graph and temporal indexes are disposable projections, rebuildable when the embedding model changes.

- **Reads:** a request is {intent, filters, token_budget, freshness, min_confidence}. The response is ranked, deduplicated and fitted to the budget. Each item carries a handle, source and confidence, and the response includes a manifest of what was left out.

- **Multi-resolution records:** every record is stored as gist, detail and raw. The engine returns the coarsest level that fits, and the client drills down by handle.

- **Exact operations stay in the engine:** counts, joins, arithmetic and time math are deterministic and never left to the client.

- **Writes:** propose, validate, commit. Types are checked at the boundary, and idempotency keys absorb retries. A conflicting write returns the claims it contradicts instead of silently succeeding. A claim with no source is stored as inference, not fact.

- **Entity resolution is built in,** because models produce name variants constantly.

- **Consolidation:** a background pass merges duplicates, writes summaries and decays untouched material. Its outputs are new claims marked as derived, and raw data is never destroyed.

- **Coordination:** leases on entities, plus subscriptions ("tell me when anything about X changes"), since agents can't afford to poll.

- **Trust:** each writer has an identity and a track record that weights confidence, and reads are capability-scoped. Stored content comes back typed as data, so instructions embedded in it are not obeyed.

## What I'd leave out

- **SQL as the primary interface**, along with mutable rows and offset pagination.

- **A vector-only store.** Embeddings are lossy and tied to a model version, so they are an index, not the data.

- **A model in the hot read path.** It adds cost and non-determinism. Summaries are precomputed at write or consolidation time, so reads stay fast and repeatable.

## The main tradeoff

Append-only storage with provenance costs space and makes "what is true now" a computed answer. I'd accept that, because for fallible writers the ability to audit and revert matters more than compactness.
