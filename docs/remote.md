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

## HTTP MCP (cloud agents, behind a Cloudflare tunnel)

D85 to D89. The same daemon can also serve MCP over Streamable HTTP, so a cloud session that cannot spawn `attest-mcp` can connect to a URL. TLS is the tunnel's: the daemon speaks plain HTTP and should listen on loopback.

```
attest-daemon --data-dir ./data --listen <mesh-ip>:<port> --token-file ./tokens \
  --http 127.0.0.1:<port> --http-host attest.example.com
cloudflared tunnel --url http://127.0.0.1:<port>      # or your named tunnel
claude mcp add --transport http attest https://attest.example.com/mcp --header "Authorization: Bearer <secret>"
```

- Auth is `Authorization: Bearer <secret>`, where the secret is a token-file secret (`attest-daemon --new-token <writer>`). The writer is the token's line; arguments cannot change it. A removed or replaced line is refused at the next request. Missing, malformed and unknown tokens all get the same 401.
- `--http-host` names the `Host` values accepted (your public hostname); without it only loopback names pass, and a non-loopback `--http` address requires it. `--http-origin` allows browser origins; none by default. Put Cloudflare Access (a service token) in front of the bearer if you want a second gate (Q21).
- `POST /mcp` only (GET is 405), `/healthz` returns the version, bodies over 4 MiB get 413, at most 64 connections in total (32 each when both listeners run, D96). The TCP and HTTP listeners share one kernel thread, one queue and the single lock.
- No OAuth: claude.ai web connectors need it and are not served yet (Q22). Cloud Claude Code sessions use the bearer header.

## Behaviour

- Wire: JSON lines, max 4 MiB. Handshake `hello` (nonce) then `auth` (HMAC-SHA256 of the nonce); then each line is a kernel request and each reply is the kernel response. `{"daemon":"status"}` returns version, snapshot, queue depth.
- A reply that makes no write progress for 30 s drops the connection and frees its slot; idle connections close after 10 min.
- One kernel thread, FIFO queue of 256, 64 connections (32 per listener when `--http` is on; `status` counts TCP only). A full queue refuses `busy`.
- Transport refusals use the kernel shape: `unauthorized`, `protocol_mismatch`, `too_large`, `busy`, `unreachable`, `timeout`.
- The client retries a dropped connection once, and a write only if it has an `idem_key`; otherwise it reports "outcome unknown, read before retrying".

## Not built

TLS, token scopes, leases, subscriptions, agent identity above the writer string (gap h), a service installer. See `docs/ai-database-gaps.md` and D78.

## Real run still to do

D83's last step: a write and a read from a second machine over the mesh. Needs the mesh address (Q18) and a token (Q20).
