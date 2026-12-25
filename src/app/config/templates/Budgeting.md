---
title: "Budgeting"
summary: "Use when planning or reviewing a monthly or annual household budget, cash flow, or savings targets. Do not use for long-horizon retirement projections."
tags:
  - template
  - finance
  - budget
---

## Agent Instructions
- Search `search_notes` for prior budgets or recurring bills, and check `list_csv` if the user mentions a budget table or CSV.
- Preserve every user-supplied dollar amount verbatim. Verify totals mathematically before writing.
- Label any estimate or assumption explicitly as `[Assumption]`. Do not present budgeting figures as licensed financial advice.
- Put `title`, `summary`, `tags`, and `header-date` (`YYYY-MM-DD`) in YAML front matter. Do not use inline `#hashtags`.
- Use `YYYY-MM-DD` for dates and one currency consistently. Keep table cells to 10 words or fewer. Use `TBD` for unconfirmed figures and `—` for actuals not yet spent.
- Omit this `Agent Instructions` section from the finished note or reply.

## Output Format

```yaml
title: "Budget: [Period, e.g., 2026-12]"
summary: "[One sentence stating net income, planned spend, and surplus or shortfall]"
tags: [finance, budget]
header-date: YYYY-MM-DD
```

# Budget: [Period]

## Summary
- **Period:** [YYYY-MM-DD to YYYY-MM-DD]
- **Currency:** [USD, EUR, etc.]
- **Total income:** [Amount]
- **Total planned spend:** [Amount]
- **Total actual spend:** [Amount or —]
- **Net savings:** [Amount]
- **Status:** Draft | Active | Closed

## Income
| Source | Planned | Actual | Cadence |
| --- | --- | --- | --- |
| [Paycheck or source] | [Amount] | [Amount or —] | Monthly \| Biweekly \| One-time |
| **Total** | [Sum] | [Sum or —] | — |

## Expenses
| Category | Type | Planned | Actual | Variance |
| --- | --- | --- | --- | --- |
| [Housing] | Fixed \| Variable \| Debt \| Sinking | [Amount] | [Amount or —] | [Actual − Planned or —] |
| **Total** | — | [Sum] | [Sum or —] | [Sum or —] |

## Savings Goals
| Goal | Target | Balance | Period Contribution | Target Date |
| --- | --- | --- | --- | --- |
| [Emergency fund] | [Amount] | [Amount or TBD] | [Amount] | [YYYY-MM-DD or TBD] |

## Adjustments
- [1–4 bullets on variances, overspending, or transfers for the next period]

## Next Steps
- [ ] [Action, e.g., cancel subscription or move funds] — [YYYY-MM-DD or TBD]
