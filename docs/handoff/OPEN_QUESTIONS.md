# Open questions — rusty_attest
Claude Code: append here instead of stopping when a question isn't blocking.
Format: `- [ ] Q<n> (<date>, blocking? y/n): <question> — interim choice: <what you did>`
Resolved items are checked and point to the D#/QA entry that answers them.

- [x] Q1 (2026-11-11, n): Do `rusty_sha2`, `rusty_serde` and `rusty_rand` build from `libs-2026.10.0`, and does `rusty_serde`'s JSON cover the envelope (maps, nested values, byte strings)? The tag contains them, but nothing was built. — interim choice: pin `libs-2026.10.0`; if a crate falls short, fix it in rusty_mill and cut a new tag (ADR-0013), do not add an external crate. → D27
- [ ] Q2 (2026-11-11, n): Which license, if any? The repo is private and none was discussed. — interim choice: no license file.
- [x] Q3 (2026-11-11, n): CI and the standard governance files (PR and issue templates, CONTRIBUTING, SECURITY, CHANGELOG)? Not discussed. — interim choice: none; `cargo test` locally. → D54 (CI); governance files are Q11
- [x] Q4 (2026-11-11, n): Exact JSON request and response field names, CLI flags and exit codes are not specified. — interim choice: the expert logs them as [default] rows as they are chosen. → D26, D28 to D48
- [ ] Q5 (2026-11-11, n): Should the first-build cost of fetching the whole monorepo be mitigated (CI cache, `net.git-fetch-with-cli`, a registry)? Raised by the owner in a separate chat; nothing decided. — interim choice: accept the cost.
- [ ] Q6 (2026-11-11, n): Should this project get a Mill Board project and cards? Not discussed. — interim choice: none created.
- [x] Q7 (2026-11-11, n): Is the crate name `attest` free on crates.io? Unchecked; matters only if the crate is ever published. — interim choice: use `attest` unpublished. → D57 (taken); remainder is Q12
- [x] Q8 (2026-11-11, n): D25 requires Windows, but the build and tests have only been run on Linux x86_64 (D27). Does the workspace, including `rusty_rand` and `File::try_lock`, build and pass on Windows? — interim choice: assume yes; check on the owner's Windows machine or in CI when Q3 is settled. → D49 (GNU target under Wine); remainder is Q10
- [x] Q9 (2026-11-11, n): Once an assertion is superseded, does it still dispute other writers' assertions? `docs/SPEC.md` § Write rules tests "neither supersedes the other" pairwise only. — interim choice: no; disputes and corroboration are computed among non-superseded assertions at the read snapshot (D38). Owner to confirm. → D53
- [x] Q10 (2026-11-12, n): Does the workspace build and pass `cargo test --workspace` on the MSVC target (`x86_64-pc-windows-msvc`) on a real Windows kernel? D49 covers only the GNU target under Wine, which emulates file locking and sync (D46). — interim choice: assume yes. Closed by Nano running `cargo test --workspace` on their Windows machine, or by Windows CI if Q3 adds it. → D56
- [ ] Q11 (2026-11-12, n): Should the repo get the standard governance files (PR and issue templates, CONTRIBUTING, SECURITY, CHANGELOG)? The CI part of Q3 is settled by D54; Nano chose no governance files for now. — interim choice: none.
- [ ] Q12 (2026-11-12, n): `attest` is taken on crates.io (D57). If the crate is ever published, what name should it use (for example `rusty_attest`)? — interim choice: keep `attest`, unpublished.
