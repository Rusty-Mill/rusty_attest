# Measurement records

The first real use of Attest (D69): benchmark and CI results, kept in one store on
Nano's Windows machine with one writer, `nano`. The catalog and conventions are D70.

## Set up (Windows)

1. Build: `cargo build --release -p attest-mcp` (gives `target\release\attest-mcp.exe`;
   the `{{plugin-name}}` manifest warnings from the rusty_mill checkout are harmless).
2. Register once for your user:
   `claude mcp add --scope user attest -- C:/src/rusty_attest/target/release/attest-mcp.exe --data-dir C:/Users/<you>/AppData/Local/attest/measurements --writer nano`
3. Keep the data dir on a local NTFS disk, not OneDrive or a network folder (D46, D56).
4. One Claude Code session at a time: the server holds the store's lock (D59).
5. In a new session, ask Claude to declare the three predicates below once.
6. Declare each subject as an entity before its first write; a write with an
   undeclared subject is refused.

## Predicates

```json
{"op":"declare_predicate","id":"bench.median_ns","definition":"Median wall time of one iteration of the subject benchmark, in nanoseconds, over the samples of one run.","value_type":"number","unit":"ns","cardinality":"single","scope":["hardware","commit","toolchain","dataset"]}
{"op":"declare_predicate","id":"bench.samples","definition":"Number of timed samples the subject benchmark's median was taken over in one run.","value_type":"number","cardinality":"single","scope":["hardware","commit","toolchain","dataset"]}
{"op":"declare_predicate","id":"ci.outcome","definition":"Result of the subject CI job: pass or fail.","value_type":"string","cardinality":"single","scope":["hardware","commit","toolchain"]}
```

## Conventions

- Subjects are declared entities: `bench:<crate>.<bench>` and `ci:<repo>.<job>`.
- `hardware`: `<machine>-<os>-<arch>` locally (`nano-win11-x86_64`), `github:<runner label>` in CI.
- `commit`: the full 40-hex sha. `toolchain`: rustc release plus host triple.
- `dataset`: leave it out when there is none, always the same way; a missing key
  matches only another missing key.
- Evidence: `capture: "tool_result"` (origin observed), `media_type` `text/plain` for
  bench output or `application/json` for a CI API result, `source` the command plus
  sha or the CI run URL, `observed_at` the run time.
- `idem_key`: `<subject>@<commit>/<hardware>/<run time>`.
- A rerun on the same scope with a different value reads disputed. To replace your
  own earlier result, name its id in `supersedes`, a single id string such as
  `"as_10"` (D38).
- If the toolchain is pinned (rusty_attest's `rust-toolchain.toml`), the pinned
  release is the `toolchain` value; no separate evidence is needed.

## Example write

Illustrative: rusty_attest has no benchmarks yet. The first real record was a
`ci.outcome` for PR #8's Windows job (2026-11-12).

```json
{"op":"write","idem_key":"bench:attest.write_batch_100@<sha>/nano-win11-x86_64/2026-11-12T16:00:00Z","batch":[{"kind":"evidence","payload":"write_batch_100  median 182340 ns  (n=50)\n","media_type":"text/plain","capture":"tool_result","source":"cmd: cargo bench -p attest --bench write -- write_batch_100 @ <sha>","observed_at":"2026-11-12T16:00:00Z"},{"kind":"assertion","subject":"bench:attest.write_batch_100","predicate":"bench.median_ns","value":182340,"qualifiers":{"hardware":"nano-win11-x86_64","commit":"<sha>","toolchain":"1.91.0-x86_64-pc-windows-msvc"},"evidence":["#0"]},{"kind":"assertion","subject":"bench:attest.write_batch_100","predicate":"bench.samples","value":50,"qualifiers":{"hardware":"nano-win11-x86_64","commit":"<sha>","toolchain":"1.91.0-x86_64-pc-windows-msvc"},"evidence":["#0"]}]}
```

## Standing rule

Copy this into `%USERPROFILE%\.claude\CLAUDE.md` on the Windows machine so every
session records without being asked (D71 to D73). It lives at user level, not in a
repo, because the server is registered per user and the store is machine-local;
cloud sessions have no attest tools and say nothing.

```markdown
## Attest: record measurements without being asked
(from rusty_attest docs/measurements.md § Standing rule)
When the `attest` MCP tools are present, record every benchmark result and CI job outcome you observe, following rusty_attest `docs/measurements.md`. Don't ask first.
- Use only the declared predicates: `bench.median_ns`, `bench.samples`, `ci.outcome` (`pass` or `fail`). If a write is refused because one of them is undeclared, declare it with the exact JSON in `docs/measurements.md` § Predicates and retry. Declare no other predicate. For any other measurement (calibration, a mean, throughput, a cancelled or skipped CI job), say it has no predicate yet.
- Record only results you observed this session as tool output (a command you ran, a CI API result you read), never from memory, a summary or what someone says.
- Skip, and say why, when a qualifier value (`hardware`, `commit`, `toolchain`) can't be read from tool output, or when a local run had uncommitted changes in the working tree.
- Declare the subject entity before its first write. Write one run per `write`: the evidence first (`capture: "tool_result"`), then assertions citing `"#0"`, with qualifiers and `idem_key` as the conventions say.
- When you rerun on the same subject, predicate and scope, read to find your earlier current assertion, then name its id in `supersedes` (one id string).
- After each write, say in one line what you recorded (subject, predicate, value, id). Say in one line anything you skipped and why. If an attest call fails (for example, another session holds the store's lock), say so in one line and retry at most once.
- If the attest tools aren't present, say nothing.
```

## When to come back

Each of these is a deferred trigger (`docs/SPEC.md` § Deferred); stop and ask before building.
- A read is too big for the model's context: context mode.
- A second session needs to write the same store: leases.
- Repeated runs crowd out reads: consolidation.
