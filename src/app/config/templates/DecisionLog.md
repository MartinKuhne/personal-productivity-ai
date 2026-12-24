---
title: "Decision Log"
summary: "Use when recording a lasting personal, technical, or work decision with options and rationale. Do not use for commercial product comparisons."
tags:
  - template
  - decision
---

## Agent Instructions
- Search related context with `search_notes` or `vector_search` to link prior decisions, constraints, or research notes.
- Put `title`, `summary`, `tags`, and `header-date` (`YYYY-MM-DD`) in YAML front matter. Do not use inline `#hashtags`.
- Separate confirmed facts from assumptions. Mark unknown costs, dates, or owners `TBD`.
- Keep table cells to 10 words or fewer. Use `YYYY-MM-DD` for dates.
- State a concrete revisit trigger so the reader knows when to reopen the decision.
- Omit this `Agent Instructions` section from the finished note or reply.

## Output Format

```yaml
title: "Decision: [Short Name]"
summary: "[One sentence stating what was decided and why]"
tags: [decision]
header-date: YYYY-MM-DD
```

# Decision: [Short Name]

## Metadata
- **Date:** [YYYY-MM-DD]
- **Status:** Proposed | Accepted | Superseded | Reversed
- **Owner:** [Name]
- **Revisit trigger:** [Date or measurable condition]

## Context
- [2–4 sentences describing the problem, stakes, and hard constraints.]

## Options
| Option | Benefit | Drawback | Risk | Verdict |
| --- | --- | --- | --- | --- |
| [Option A] | [Main gain] | [Main cost] | Low \| Med \| High | Chosen \| Rejected \| Deferred |
| [Option B] | [Main gain] | [Main cost] | Low \| Med \| High | Chosen \| Rejected \| Deferred |

## Decision
- [State the chosen option and the decisive reason in 2–4 sentences.]

## Assumptions
- [Assumption that must hold for this choice to remain valid]

## Consequences
- **Expected upside:** [Concrete result]
- **Accepted trade-off:** [Cost or constraint taken on]

## Next Steps
- [ ] [Implementation step] — [Owner] — [YYYY-MM-DD or TBD]

## References
- [Related note title or URL] — [Relevance]
