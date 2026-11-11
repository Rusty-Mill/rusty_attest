# Open questions — rusty_attest
Claude Code: append here instead of stopping when a question isn't blocking.
Format: `- [ ] Q<n> (<date>, blocking? y/n): <question> — interim choice: <what you did>`
Resolved items are checked and point to the D#/QA entry that answers them.

- [ ] Q1 (2026-11-11, n): Do `rusty_sha2`, `rusty_serde` and `rusty_rand` build from `libs-2026.10.0`, and does `rusty_serde`'s JSON cover the envelope (maps, nested values, byte strings)? The tag contains them, but nothing was built. — interim choice: pin `libs-2026.10.0`; if a crate falls short, fix it in rusty_mill and cut a new tag (ADR-0013), do not add an external crate.
- [ ] Q2 (2026-11-11, n): Which license, if any? The repo is private and none was discussed. — interim choice: no license file.
- [ ] Q3 (2026-11-11, n): CI and the standard governance files (PR and issue templates, CONTRIBUTING, SECURITY, CHANGELOG)? Not discussed. — interim choice: none; `cargo test` locally.
- [ ] Q4 (2026-11-11, n): Exact JSON request and response field names, CLI flags and exit codes are not specified. — interim choice: the expert logs them as [default] rows as they are chosen.
- [ ] Q5 (2026-11-11, n): Should the first-build cost of fetching the whole monorepo be mitigated (CI cache, `net.git-fetch-with-cli`, a registry)? Raised by the owner in a separate chat; nothing decided. — interim choice: accept the cost.
- [ ] Q6 (2026-11-11, n): Should this project get a Mill Board project and cards? Not discussed. — interim choice: none created.
- [ ] Q7 (2026-11-11, n): Is the crate name `attest` free on crates.io? Unchecked; matters only if the crate is ever published. — interim choice: use `attest` unpublished.
