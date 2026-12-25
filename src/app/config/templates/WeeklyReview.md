---
title: "Weekly Review"
summary: "Use when running a weekly review across calendar events, emails, open tasks, and notes to set priorities for the coming week."
tags:
  - template
  - review
  - weekly
---

## Agent Instructions
- Pull real state before drafting: check `get_calendar` for the past and upcoming 7 days, `search_email` for unread/flagged or waiting messages, and `trello_get_cards` if Trello is configured. Skip unavailable integrations and note them as `Not checked`.
- Search `search_notes` for the previous week's review or active `ProjectPlan` notes to carry forward unfinished commitments.
- Limit `Next Week Priorities` to 3–5 concrete outcomes, not a wish list.
- Put `title`, `summary`, `tags`, and `header-date` (`YYYY-MM-DD`) in YAML front matter. Do not use inline `#hashtags`.
- Use `YYYY-MM-DD` for dates and keep table cells to 10 words or fewer. Never invent events, emails, or tasks.
- Omit this `Agent Instructions` section from the finished note or reply.

## Output Format

```yaml
title: "Weekly Review: [YYYY-MM-DD]"
summary: "[One sentence summarizing last week's progress and this week's top priority]"
tags: [review, weekly]
header-date: YYYY-MM-DD
```

# Weekly Review: [YYYY-MM-DD]

## Coverage
- **Period reviewed:** [YYYY-MM-DD to YYYY-MM-DD]
- **Calendar checked:** Yes | Not checked
- **Email checked:** Yes | Not checked
- **Trello checked:** Yes | Not checked
- **Notes checked:** Yes | Not checked

## Wins
- [Completed outcome from the past week — 2–5 bullets]

## Carryover
| Item | Source | Status | Next Action |
| --- | --- | --- | --- |
| [Open item] | Calendar \| Email \| Trello \| Note | Delayed \| Blocked \| Drop | [Concrete step] |

## Waiting On
- [Person or vendor] — [Topic] — [Follow-up YYYY-MM-DD]

## Upcoming Schedule
| Date | Event | Prep Needed |
| --- | --- | --- |
| [YYYY-MM-DD] | [Key event or deadline] | [Action or None] |

## Priorities
*Select 3–5 concrete outcomes for the coming week.*
1. [Outcome 1]
2. [Outcome 2]
3. [Outcome 3]

## Admin Cleanup
- [ ] Process inbox and flagged emails
- [ ] Update active project notes
- [ ] Confirm bills, appointments, and travel items for next 14 days

## Notes
- [Pattern noticed, energy/load check, or adjustment for next week]
