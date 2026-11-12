# Implementer Q&A — rusty_attest
Questions an implementer would ask, answered from the design chat and `docs/SPEC.md`.
The expert adds entries as questions are asked. Each answer cites its source.

## Intent and scope
- **Q:** Who uses this? **A:** AI models and agents only; no human-facing interface. [stated] Owner's first prompt: "a DBMS that was used only by ai models".
- **Q:** Spike or meant to last? **A:** Meant to last. The kernel is the first build of a real system, so the standing test and docs rules apply. [default] D5, D8.
- **Q:** What is done for the first slice? **A:** The seven tests in `docs/SPEC.md` § Done when. [default] D21.
- **Q:** Can I add an MCP server, vector search or context mode now? **A:** No. Each is deferred with a trigger in `docs/SPEC.md` § Deferred. [default] D22.
- **Q:** Can a model run inside the kernel? **A:** No. [default] D9.
- **Q:** Is the MCP adapter still deferred? **A:** No. Its trigger is met and it is the second slice; the CLI stays. This replaces the MCP part of "Can I add an MCP server, vector search or context mode now?" above; the rest stay deferred. [stated] D58.

## Shape
- **Q:** Library, CLI or service? **A:** A library crate plus a thin CLI adapter. No server. [default] D14, D15.
- **Q:** Where does file I/O live? **A:** Only in `crates/attest/src/store/` and the CLI. `domain/` has none. [default] D14; rule from D8.
- **Q:** Does it reuse an existing database project? **A:** No. It is its own repo and does not build on one. [stated] D3.

## Data
- **Q:** What is the source of truth? **A:** The envelope log plus body segments. Indexes are memory only. [default] D10, D13.
- **Q:** Is anything ever updated in place? **A:** No. A change is a new record; an assertion is replaced by a new one that names it in `supersedes`. `docs/SPEC.md` § Objects. [default]
- **Q:** What is the id format? **A:** Type prefix plus lsn. [default] D20.
- **Q:** What is a snapshot? **A:** An lsn. `docs/SPEC.md` § Storage. [default]
- **Q:** Which unknowns can a read return? **A:** Two: no evidence, and conflicting. `docs/SPEC.md` § Rulings. [default]

## Behaviour and errors
- **Q:** What happens on a bad write? **A:** The whole batch is refused and nothing is written. The refusal carries a code, the offending field and a corrected example. `docs/SPEC.md` § Write rules, § Operations. [default]
- **Q:** What happens when two claims conflict? **A:** Both are kept and read as disputed; the receipt lists the other side. The engine never picks. [default] D17.
- **Q:** What if the same write is sent twice? **A:** Same key and request returns the original receipt; same key with a different request is refused. [default] D18.
- **Q:** Is there concurrency? **A:** One writer process. No async. [default] D12, D24.
- **Q:** What if the process dies mid-write? **A:** Records after the last commit are truncated on open. Corruption before the tail refuses to open. [default] D12.

## Interfaces
- **Q:** What is the API? **A:** The nine operations in `docs/SPEC.md` § Operations, as JSON over stdin and stdout. [default] D15.
- **Q:** Exact JSON field names, exit codes, CLI flags? **A:** Not specified. Ask the expert; these are implementation detail. [open] Q4.
- **Q:** Are the field names, CLI flags and exit codes settled now? **A:** Yes; this replaces the [open] entry above. Wire format D28, D29, D40, D43; CLI D26, D45; operations D34, D42, D44; semantics D33, D35 to D39, D41. [default]

## Stack and dependencies
- **Q:** Language? **A:** Rust. [stated] D7.
- **Q:** May I add a crate from crates.io? **A:** No. Escalate. [agreed] D4.
- **Q:** Which crates do I use for hashing, JSON and randomness? **A:** `rusty_sha2`, `rusty_serde`, `rusty_rand`. Not `rusty_json`. [agreed] D4.
- **Q:** How do I depend on them? **A:** Git dependencies on `https://github.com/Rusty-Mill/rusty_mill`, all pinned to the same `libs-*` tag. rusty_mill `docs/adr/0013-consume-monorepo-crates-by-libs-tag.md`. [agreed] D4.
- **Q:** Does `libs-2026.10.0` contain the three crates? **A:** Yes. The tag's tree holds `rusty_sha2`, `rusty_rand`, `rusty_serde`, and their first-party dependencies `rusty_crypto_key` and `rusty_libc` (checked 2026-11-11 with `git ls-tree`). Not checked: that they build, or that their APIs at that tag match `main`. [default]
- **Q:** Do they build, and does `rusty_serde`'s JSON cover the envelope? **A:** Yes on Linux x86_64 with toolchain 1.98.1 (workspace `rust-version = "1.98.1"`); Windows unchecked (Q8). JSON has no byte type, so bytes travel as hex or text (D28). [default] D27.
- **Q:** Edition and toolchain? **A:** Match rusty_mill at the pinned tag. [default] D23.
- **Q:** First build is slow because Cargo fetches the whole monorepo. Fix it? **A:** Accept it for now; it is a first-fetch cost. No mitigation was decided. [open] Q5.

## Environment and delivery
- **Q:** Where must it run? **A:** Windows and Linux. [default] D25.
- **Q:** CI, license, governance files? **A:** Not decided. [open] Q2, Q3.
- **Q:** Does it build and pass on Windows? **A:** On `x86_64-pc-windows-gnu` under Wine, yes: all 39 tests pass. MSVC on real Windows is unchecked (Q10). This replaces "Windows unchecked (Q8)" in the Stack entry above. [default] D49.
- **Q:** How is the MCP adapter built and when is it done? **A:** Crate `crates/attest-mcp`, binary `attest-mcp`, same flags as the CLI, MCP over stdio, one tool per op, kernel response as `structuredContent` plus text. Done means dispatch and integration tests plus one headless Claude Code run with only the attest tools. [default] D59 to D64.
- **Q:** Can a subagent do the manual cold-start run with a real model? **A:** Yes, if it sees only the `describe()` output and the goal, can only talk to `attest-cli`, and its transcript is recorded. [default] D50.
- **Q:** Has the manual cold-start run been done? **A:** Yes, on 2026-11-12 with Sonnet. It passed in 7 requests with no refusals. It counts if the subagent's tool log shows only `attest-cli` calls. Nano's own run is optional. [default] D51.
- **Q:** Did the cold-start run meet D50's no-repo-access condition, and where is it recorded? **A:** Yes: the tool log shows only `attest-cli` calls. The transcript is `docs/handoff/runs/cold-start-2026-11-12.md`. [default] D55.
- **Q:** Is there CI? **A:** Yes: one workflow running fmt, clippy and tests on Linux and Windows MSVC, with no governance files. This replaces the CI part of "CI, license, governance files? Not decided" above; license (Q2) and governance files (Q11) stay open. [stated] D54.
- **Q:** Secrets? **A:** None needed.

## Quality bar
- **Q:** Which tests? **A:** The seven acceptance tests, plus unit tests for non-trivial logic with failure and boundary cases. [stated] D8; [default] D21.
- **Q:** Performance target? **A:** None set. Do not optimise ahead of measurement. `docs/SPEC.md` § Deferred. [default]

## Sequencing
- **Q:** What first? **A:** Confirm the three crates build from the pinned tag, then the store (framing, hash chain, recovery), then objects and catalog, then writes, then exact reads, then `describe()` and the CLI. [default] Order proposed in the design chat, not discussed.
