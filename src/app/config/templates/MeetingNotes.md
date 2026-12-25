---
title: "Meeting Notes"
summary: "Use when capturing notes, decisions, and action items from a meeting or call. Do not use for personal appointment preparation."
tags:
  - template
  - meeting
---

## Agent Instructions
- Check `get_calendar` or `search_notes` for attendees, agenda, and prior meeting notes when details are missing.
- Distill discussion into outcomes and commitments rather than transcribing raw filler.
- Assign an owner and due date (`YYYY-MM-DD` or `TBD`) to every action item; offer `trello_create_card` only if the user asks to track tasks externally.
- Put `title`, `summary`, `tags`, and `header-date` (`YYYY-MM-DD`) in YAML front matter. Do not use inline `#hashtags`.
- Keep table cells to 10 words or fewer. Never invent attendee names, decisions, or deadlines.
- Omit this `Agent Instructions` section from the finished note or reply.

## Output Format

```yaml
title: "Meeting: [Topic] — [YYYY-MM-DD]"
summary: "[One sentence stating the main outcome or decision]"
tags: [meeting]
header-date: YYYY-MM-DD
```

# Meeting: [Topic]

## Details
- **Date:** [YYYY-MM-DD]
- **Time:** [HH:MM–HH:MM TZ or TBD]
- **Attendees:** [Name (Role), ...]
- **Facilitator:** [Name or TBD]
- **Purpose:** [Single sentence]

## Summary
- [2–4 concise bullets covering the outcomes that matter]

## Decisions
*Include only explicit decisions reached; write `None` if no decision was finalized.*
| Decision | Rationale | Owner | Status |
| --- | --- | --- | --- |
| [What was decided] | [Why] | [Name] | Agreed \| Provisional \| Deferred |

## Action Items
- [ ] [Task] — [Owner] — [YYYY-MM-DD or TBD]

## Discussion
- **[Topic]:** [Concise facts, options raised, and unresolved points]

## Parking Lot
- [Open question or deferred item for a future meeting]

## Next Meeting
- **Date:** [YYYY-MM-DD or TBD]
- **Prep:** [What to review beforehand]
