---
title: "Retirement Planning"
summary: "Use when modeling long-term retirement goals, account balances, contributions, withdrawal strategy, and milestones. Do not use for monthly household budgets."
tags:
  - template
  - finance
  - retirement
---

## Agent Instructions
- Search `search_notes` for prior retirement snapshots, tax rules, or pension notes, and check `list_csv` if the user references spreadsheet data.
- Preserve every user-supplied balance, contribution, age, and tax figure verbatim. Show every formula or assumption behind calculated projections.
- Label all return rates, inflation assumptions, and withdrawal rates clearly as `[Assumption]`, not guarantees. State plainly that this is a planning note, not licensed financial or tax advice.
- Put `title`, `summary`, `tags`, and `header-date` (`YYYY-MM-DD`) in YAML front matter. Do not use inline `#hashtags`.
- Use `YYYY-MM-DD` for dates, one currency consistently, and `TBD` for missing figures. Keep table cells to 10 words or fewer.
- Omit this `Agent Instructions` section from the finished note or reply.

## Output Format

```yaml
title: "Retirement Plan: [YYYY-MM-DD Snapshot]"
summary: "[One sentence stating target retirement age, annual spending goal, and current funding gap or status]"
tags: [finance, retirement]
header-date: YYYY-MM-DD
```

# Retirement Plan: [YYYY-MM-DD]

## Targets
- **As of:** [YYYY-MM-DD]
- **Currency:** [USD, EUR, etc.]
- **Target retirement age:** [Age or YYYY-MM-DD]
- **Planning horizon:** [Through age N]
- **Target annual spending:** [Amount in today's dollars]
- **Assumed annual inflation:** [Rate — `[Assumption]`]
- **Assumed real return:** [Rate — `[Assumption]`]
- **Target portfolio:** [Amount and basis, e.g., 25x annual gap]

## Accounts
| Account | Tax Type | Balance | Annual Contribution | Employer Match | Allocation |
| --- | --- | --- | --- | --- | --- |
| [401(k) / IRA / Brokerage] | Pre-tax \| Roth \| Taxable \| Cash | [Amount] | [Amount] | [Amount or N/A] | [e.g., 80/20] |
| **Total** | — | [Sum] | [Sum] | [Sum] | — |

## Income Sources
| Source | Start Age | Est. Annual Amount | Inflation Indexed | Status |
| --- | --- | --- | --- | --- |
| [Social Security / Pension / Rental] | [Age] | [Amount or TBD] | Yes \| No \| Partial | Confirmed \| Estimate \| TBD |

## Projections
*State the compounding formula or tool used above this table.*
| Scenario | Real Return | Projected Balance at Target Age | Est. Annual Withdrawal | Gap vs. Target |
| --- | --- | --- | --- | --- |
| Conservative | [Rate] | [Amount] | [Amount] | [Surplus / Shortfall] |
| Base | [Rate] | [Amount] | [Amount] | [Surplus / Shortfall] |
| Optimistic | [Rate] | [Amount] | [Amount] | [Surplus / Shortfall] |

## Drawdown Strategy
- **Withdrawal rate:** [Rate and guardrails, e.g., 4% initial rule]
- **Account sequence:** [Order of Taxable, Pre-tax, Roth, and why]
- **Healthcare plan:** [Bridge coverage before eligibility age and long-term care note]
- **Tax planning:** [Roth conversions, RMDs, capital-gains bracket notes]

## Milestones
- [ ] [Age or YYYY-MM-DD] — [Concrete milestone, e.g., catch-up contributions or debt payoff]

## Review Triggers
- [Annual review date, income jump, tax-law change, or major life event]

## Next Steps
- [ ] [Action, e.g., confirm beneficiary designations or rebalance] — [YYYY-MM-DD or TBD]
