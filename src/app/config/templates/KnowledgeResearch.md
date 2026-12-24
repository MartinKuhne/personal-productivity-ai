---
title: "Knowledge Research"
summary: "Use when researching a concept, domain, or question to produce a cited synthesis. Do not use for commercial product comparisons or formal decisions."
tags:
  - template
  - research
  - knowledge
---

## Agent Instructions
- Consult local notes first with `search_notes` or `vector_search` before calling `web_search` or `web_fetch`.
- Put `title`, `summary`, `tags`, and `header-date` (`YYYY-MM-DD`) in YAML front matter. Do not use inline `#hashtags`.
- Cite claims inline using `[1]`, `[2]` mapped to the `Sources` section. Label unverified points `Unverified` or `TBD`. Never invent URLs or citations.
- Do not repeat the same bullet list in both `Summary` and `Findings`; keep `Summary` to the thesis and verdict only.
- Include the `Comparison` table only when weighing competing theories, methods, or perspectives. Keep table cells to 10 words or fewer.
- Omit this `Agent Instructions` section from the finished note or reply.

## Output Format

```yaml
title: "Research: [Topic]"
summary: "[One sentence stating the question answered and main conclusion]"
tags: [research, knowledge]
header-date: YYYY-MM-DD
```

# Research: [Topic]

## Summary
- **As of:** [YYYY-MM-DD]
- **Confidence:** High | Medium | Low
- [2–4 sentences stating the thesis and direct answer.]

## Scope
- **Question:** [Primary question]
- **Included:** [Boundaries, domain, timeframe]
- **Excluded:** [Out-of-scope areas]

## Findings
*Use 2–5 concept subsections.*

### [Concept or Theme]
- [Core definition or mechanism with inline citations]
- [Supporting evidence, data, or examples]

## Comparison
*Include only when comparing competing approaches or claims.*
| Dimension | [Perspective A] | [Perspective B] | Evidence |
| --- | --- | --- | --- |
| [Criterion] | [Short fact] | [Short fact] | Strong \| Mixed \| Weak |

## Caveats
- [Conflicting evidence, edge cases, methodological limits, or assumptions that could break the thesis]

## Open Questions
- [ ] [Unresolved question or follow-up check]

## Sources
1. [[Title]]([URL or local path]) — [Author/date; primary or secondary; reliability note]
