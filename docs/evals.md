# Agent-evaluation records

The second use of Attest (D74): results of agent-evaluation runs, in the same store as
`docs/measurements.md`, with the same writer `nano` and the same set-up. Conventions not
restated here (entity declaration, `idem_key`, `supersedes`, one run per `write`) are
those of `docs/measurements.md` § Conventions.

## Predicates

All `single`; scope `model`, `prompt_version`, `skill_pack`, `commit`.

```json
{"op":"declare_predicate","id":"eval.score","definition":"Score the subject evaluation case received in one run, on the scale the suite defines.","value_type":"number","cardinality":"single","scope":["model","prompt_version","skill_pack","commit"]}
{"op":"declare_predicate","id":"eval.findings_count","definition":"Number of findings the subject evaluation case reported or produced in one run.","value_type":"number","cardinality":"single","scope":["model","prompt_version","skill_pack","commit"]}
{"op":"declare_predicate","id":"eval.outcome","definition":"Result of the subject evaluation case in one run: pass or fail.","value_type":"string","cardinality":"single","scope":["model","prompt_version","skill_pack","commit"]}
```

Subjects are declared entities, `eval:<suite>.<case>`. Qualifier values: `model` is the
model id as the run reports it; `prompt_version` is a version label or the short hash of
the prompt file; `skill_pack` is the pack name and version (leave the key out, always the
same way, when none was loaded); `commit` is the full 40-hex sha of the repo evaluated.

## Capture rule

- A number counted from tool output or a transcript (findings counted in a report file,
  a score a scoring script printed, a pass/fail exit status) uses `capture: "tool_result"`;
  Attest records origin `observed`. `source` is the command or transcript path.
- A number the agent states from its own judgment (a self-assigned score, an estimate of
  findings) uses `capture: "agent_statement"`; origin is `reported`.
- When unsure which applies, use `agent_statement`: an understated origin can be
  superseded later, an overstated one misleads.

## Example write

Illustrative. A cold audit of rusty_attest whose findings were counted from the report file.

```json
{"op":"write","idem_key":"eval:rust_audit.cold_audit@<sha>/2026-11-14T18:00:00Z","batch":[{"kind":"evidence","payload":"report.md: 7 findings (3 lints, 2 gaps, 2 bugs)\n","media_type":"text/plain","capture":"tool_result","source":"cmd: grep -c '^- finding' report.md; transcript runs/audit-2026-11-14.md","observed_at":"2026-11-14T18:00:00Z"},{"kind":"assertion","subject":"eval:rust_audit.cold_audit","predicate":"eval.findings_count","value":7,"qualifiers":{"model":"claude-sonnet-5-5","prompt_version":"v2","skill_pack":"rust-pack-0.1","commit":"<sha>"},"evidence":["#0"]},{"kind":"assertion","subject":"eval:rust_audit.cold_audit","predicate":"eval.outcome","value":"pass","qualifiers":{"model":"claude-sonnet-5-5","prompt_version":"v2","skill_pack":"rust-pack-0.1","commit":"<sha>"},"evidence":["#0"]}]}
```

A score the agent assigned itself would be a second evidence item with
`capture: "agent_statement"` and its own assertion citing `"#1"`.

## Auto-recording: not yet

D72 lets auto-recording write only D70's predicates, and says to mention any other
measurement as unrecorded. That holds for these three: until a rule change is agreed,
eval results are recorded only when Nano or the session is asked to, and an unprompted
session mentions them as unrecorded.

### Proposed addition to the standing rule (not applied)

For `docs/measurements.md` § Standing rule, if adopted:

```markdown
- Also record agent-evaluation runs you observed this session, with the predicates in rusty_attest `docs/evals.md` (`eval.score`, `eval.findings_count`, `eval.outcome`). Declare them from that file's JSON if refused as undeclared. Use `capture: "tool_result"` only for a number tool output or a transcript count produced, else `agent_statement`. Skip, and say why, when `model`, `prompt_version` or `commit` can't be read from the run, or the working tree had uncommitted changes.
```

Judgment: wait. A model-judged score is a self-report, so unattended recording invites
the wrong `capture` (D72's concern about a wrong permanent record); `prompt_version` and
`skill_pack` have no tool-readable source yet. Hand-record a few runs first, then adopt
the addition by a new D-row that supersedes D72 in part.
