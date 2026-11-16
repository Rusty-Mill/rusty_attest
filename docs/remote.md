# Remote access: the Attest daemon

D77 to D84. One `attest-daemon` owns the store and its lock (D46); clients, including `attest-mcp --remote`, talk to it over plain TCP on the mesh address. Encryption is the mesh's (D84); the secret never crosses the wire (D80).

## Run the daemon (BaileyAi)

```
attest-daemon --new-token nano --token-file ./tokens        # prints nano:<secret> once
attest-daemon --data-dir ./data --listen <mesh-ip>:<port> --token-file ./tokens
```

`--listen` has no default; `0.0.0.0` and `::` need `--allow-any-interface`. On Unix the token file must be `chmod 600`. Delete or change a line to revoke or rotate: the daemon re-checks the credential before every request, so live connections are cut at their next request, no restart. `--new-token` refuses an existing token file that group or others can access. One token per client (`nano-windows`, `cloud-claude`, ...) keeps provenance by source (Q20). The daemon exits 1 if the store is locked; local CLI/MCP on that data dir are then refused `locked`.

## Connect a client

Give the client a file holding its own line (`<writer>:<secret>`), then:

```
claude mcp add --scope user attest -- attest-mcp --remote <mesh-ip>:<port> --token-file /path/to/token
```

Env `ATTEST_REMOTE` and `ATTEST_TOKEN_FILE` work too. `--writer` and `--data-dir` are refused with `--remote`: the token sets the writer.

## Behaviour

- Wire: JSON lines, max 4 MiB. Handshake `hello` (nonce) then `auth` (HMAC-SHA256 of the nonce); then each line is a kernel request and each reply is the kernel response. `{"daemon":"status"}` returns version, snapshot, queue depth.
- A reply that makes no write progress for 30 s drops the connection and frees its slot; idle connections close after 10 min.
- One kernel thread, FIFO queue of 256, 64 connections. A full queue refuses `busy`.
- Transport refusals use the kernel shape: `unauthorized`, `protocol_mismatch`, `too_large`, `busy`, `unreachable`, `timeout`.
- The client retries a dropped connection once, and a write only if it has an `idem_key`; otherwise it reports "outcome unknown, read before retrying".

## Not built

TLS, token scopes, leases, subscriptions, agent identity above the writer string (gap h), a service installer. See `docs/ai-database-gaps.md` and D78.

## Real run still to do

D83's last step: a write and a read from a second machine over the mesh. Needs the mesh address (Q18) and a token (Q20).
