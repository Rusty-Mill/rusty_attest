# rusty_attest

Attest is a database for AI-model clients: an append-only log of sourced
claims, where nothing is stored without evidence and nothing is edited in
place.

Status: the kernel (first slice), its MCP adapter (second slice) and the
remote daemon (D77 to D84, `docs/remote.md`) are built. Tests run in CI on Linux and Windows (MSVC).

```
cargo test --workspace
printf '%s\n' '{"op":"describe"}' | cargo run -q -p attest-cli -- --data-dir ./data --writer me
```

`attest-cli` reads one JSON request per line on stdin and writes one JSON
response per line. Start with `{"op":"describe"}`: it returns every
operation with an example to copy.

## Use it from an MCP client

`attest-mcp` is an MCP stdio server with one tool per operation. Build it,
then register it with Claude Code:

```
cargo build --release -p attest-mcp
claude mcp add attest -- /path/to/target/release/attest-mcp --data-dir /path/to/data --writer me
```

Or in a project's `.mcp.json`:

```json
{
  "mcpServers": {
    "attest": {
      "type": "stdio",
      "command": "/path/to/target/release/attest-mcp",
      "args": ["--data-dir", "/path/to/data", "--writer", "me"]
    }
  }
}
```

The model should call the `describe` tool first. `--writer` names whoever
writes; without it, writes are refused. The server holds the store's lock
while it runs, so `attest-cli` cannot open the same data directory at the
same time.

## Layout

- `crates/attest/src/domain/`: objects, validation, the conflict rule and
  queries; no file I/O.
- `crates/attest/src/store/`: segment files, framing, hash chain and recovery,
  plus an in-memory log for tests.
- `crates/attest/src/adapter.rs`: flags and clock shared by both adapters.
- `crates/attest-cli/`: the JSON command-line adapter.
- `crates/attest-mcp/`: the MCP stdio adapter.
- `fixtures/corpus.jsonl`: the acceptance-test corpus.

- [Measurement records](docs/measurements.md): the first real use and its setup.
- [Build spec 2.0](docs/SPEC.md): the single-node kernel to build first, its
  acceptance tests, and what is deferred.
