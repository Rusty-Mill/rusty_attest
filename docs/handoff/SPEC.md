# Attest (rusty_attest) — spec
Design chat: https://claude.ai/code/session_017VLiNh4jtmJqAuDHLyAwir (2026-11-10 to 2026-11-11) · remind-me tag `rusty_attest`
Owner: David Bailey, "Nano" (baileyrd) — the person whose words count as `[stated]`
Tags: [stated] [agreed] [default] [open].

**Binding text: [`docs/SPEC.md`](../SPEC.md).** This file is a short index of
it. Where the two differ, `docs/SPEC.md` wins. Decisions and their provenance
are in `docs/handoff/DECISIONS.md`.

## Intent
A database whose only clients are AI models. It stores sourced claims in an
append-only log: nothing is stored without a source and nothing is edited in
place. The first build is a single-node kernel that proves the central claims:
every result traces to its origin, and losing the indexes loses nothing.

## Scope
- In: the kernel in `docs/SPEC.md` (log, four object types, predicate catalog,
  idempotent writes, rule-based conflict flag, exact reads, `describe()`,
  a JSON command-line adapter).
- Second slice: an MCP adapter, `attest-mcp`, on the same JSON contract.
  [stated] D58; design D59 to D64.
- Out: everything else in `docs/SPEC.md` § Deferred. Tempting ones:
  context mode and token budgets, vector search, any model inside the kernel,
  authentication, deletion.

## Constraints
- Rust. [stated] D7
- Plain append-only segment files; no embedded storage engine. [stated] D2
- No external crates; `rusty_sha2`, `rusty_serde`, `rusty_rand` from
  `Rusty-Mill/rusty_mill`, pinned to one `libs-*` tag. [agreed] D4
- JSON envelopes. [agreed] D6
- The owner's standing code rules apply. [stated] D8

## Shape
```
crates/attest/src/domain/   objects, validation, conflict rule, queries (no file I/O)
crates/attest/src/store/    segments, framing, recovery, hash chain
crates/attest-cli/          JSON requests on stdin, responses on stdout
crates/attest-mcp/          MCP stdio server: one tool per operation (D58, D63)
fixtures/                   acceptance-test corpus
```
The domain depends on a log trait with two implementations: the file store and
an in-memory store for tests. [default] D14

## Acceptance — first slice
The seven tests in `docs/SPEC.md` § Done when:
- [x] Provenance
- [x] Conflict
- [x] Exact read
- [x] Idempotency
- [x] Recovery
- [x] Rebuild
- [x] Cold start (scripted client; the one manual run with a real model is still owed)

## Acceptance — second slice: MCP adapter
Trigger met: "A model client needs to call the kernel directly" (`docs/SPEC.md`
§ Deferred). [stated] D58. Done when (D64):
- [x] Dispatch unit tests (initialize and version negotiation, tools/list,
  tools/call success and refusal, errors, notifications)
- [x] Integration test: spawn `attest-mcp`, initialize, declare_predicate,
  write, read_exact
- [x] A real MCP client (headless Claude Code with only the attest tools)
  declares, writes and reads from the goal alone; transcript in
  `runs/mcp-client-2026-11-12.md`
- [x] README shows the `claude mcp add` and `.mcp.json` setup
