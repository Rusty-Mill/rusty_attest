# rusty_attest

Attest is a database for AI-model clients: an append-only log of sourced
claims, where nothing is stored without evidence and nothing is edited in
place.

Status: first slice built. The seven acceptance tests in the spec pass on
Linux; Windows is unchecked (`docs/handoff/OPEN_QUESTIONS.md` Q8).

```
cargo test --workspace
printf '%s\n' '{"op":"describe"}' | cargo run -q -p attest-cli -- --data-dir ./data --writer me
```

`attest-cli` reads one JSON request per line on stdin and writes one JSON
response per line. Start with `{"op":"describe"}`: it returns every
operation with an example to copy.

- `crates/attest/src/domain/`: objects, validation, the conflict rule and
  queries; no file I/O.
- `crates/attest/src/store/`: segment files, framing, hash chain and recovery,
  plus an in-memory log for tests.
- `crates/attest-cli/`: the JSON command-line adapter.
- `fixtures/corpus.jsonl`: the acceptance-test corpus.

- [Build spec 2.0](docs/SPEC.md): the single-node kernel to build first, its
  acceptance tests, and what is deferred.
