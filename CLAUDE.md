# rusty_attest

Attest is a database for AI-model clients. The binding spec is
[`docs/SPEC.md`](docs/SPEC.md); decisions and their reasons are in
[`docs/handoff/`](docs/handoff/).

## Project experts
Before asking the user any design, scope or behaviour question, ask the
expert for the paths involved. Never ask the user first.

| Paths | Expert |
|---|---|
| `**` | `rusty-attest-expert` |

Call it with `subagent_type: "rusty-attest-expert"`. **Fallback:** if that type isn't
available (cloud sessions can fail to load agents), read
`.claude/agents/rusty-attest-expert.md` fresh at call time, spawn a general-purpose Agent
whose prompt is the file's body (everything after the frontmatter) followed by
the question. That counts as the expert. Never answer without it, and never
copy the file's text anywhere.
- ANSWER: act on it; the source is cited.
- ESCALATE: ask the user exactly that block: question, options,
  recommendation. Nothing more.
- When the user answers, pass the answer to the expert to record.
  Don't write DECISIONS.md or remind-me yourself; one writer keeps each
  answer recorded exactly once.
- Non-blocking? Take the expert's recommendation, keep going, and add the
  question to the pack's OPEN_QUESTIONS.md.
