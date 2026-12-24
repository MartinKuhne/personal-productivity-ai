---
title: "Product Research"
summary: "Use when comparing commercial products, tools, or services to make a purchase or adoption choice. Do not use for general topic research."
tags:
  - template
  - research
  - product
---

## Agent Instructions
- Search local notes first with `search_notes` for existing constraints, prior purchases, or preferences before calling `web_search` or `web_fetch`.
- Put `title`, `summary`, `tags`, and `header-date` (`YYYY-MM-DD`) in YAML front matter. Do not use inline `#hashtags`.
- Include the exact same shortlisted candidates (2–5 total) in both `Shortlist` and `Evaluations`.
- Separate vendor claims from independent user or reviewer evidence; note review recency and sample size when available.
- Format prices with currency and billing cadence (for example, `$49 one-time` or `$12/mo`), dated `as of YYYY-MM-DD`. Use `TBD` for unverified specs, prices, or warranty terms; never invent them.
- Keep table cells to 10 words or fewer.
- Omit this `Agent Instructions` section from the finished note or reply.

## Output Format

```yaml
title: "Product Research: [Category or Decision]"
summary: "[One sentence stating the recommended option and main reason]"
tags: [research, product]
header-date: YYYY-MM-DD
```

# Product Research: [Category or Decision]

## Goal
- **Problem:** [One sentence stating what the product must solve]
- **Decision date:** [YYYY-MM-DD or TBD]
- **Price baseline date:** [YYYY-MM-DD]

## Requirements
- **Must have:** [Measurable requirement]
- **Nice to have:** [Optional preference]
- **Constraints:** [Budget ceiling, platform, size, privacy, or region]

## Shortlist
*Include every shortlisted candidate (2–5 total).*
| Candidate | Price | Fit | Reliability | Trade-off | Verdict |
| --- | --- | --- | --- | --- | --- |
| [Candidate A] | [$X one-time \| $X/mo] | Meets \| Partial \| Miss | Strong \| Mixed \| Unproven | [Main compromise] | Recommended \| Runner-up \| Eliminated |
| [Candidate B] | [$X one-time \| $X/mo] | Meets \| Partial \| Miss | Strong \| Mixed \| Unproven | [Main compromise] | Recommended \| Runner-up \| Eliminated |

## Evaluations
*Write one subsection per candidate in `Shortlist`, in the same order.*

### [Candidate A]
- **Summary:** [1–2 sentences]
- **Strengths:** [Specific, verified advantages]
- **Weaknesses:** [Specific limits or missing requirements]
- **Evidence:** [Independent reviews, recency, recurring issues vs. vendor specs]

## Total Cost
| Candidate | Upfront | Annual Ongoing | Warranty or Return | Hidden Risks |
| --- | --- | --- | --- | --- |
| [Candidate A] | [Amount or TBD] | [Amount or $0] | [Term or TBD] | [Lock-in, parts, accessories] |

## Recommendation
- **Recommended:** [Winner and decisive reason in 2–3 sentences]
- **Runner-up:** [Alternative and exact condition that would flip the choice]

## Next Steps
- [ ] [Trial, quote, or purchase check] — [YYYY-MM-DD or TBD]

## Sources
1. [[Title]]([URL]) — [Vendor spec | Independent review; YYYY-MM-DD]
