---
title: "Person Note"
summary: "Use when recording personal context, preferences, and dated interaction history for an individual contact beyond a basic address entry."
tags:
  - template
  - people
  - crm
---

## Agent Instructions
- Check `search_contact`, `search_email`, and `get_calendar` only for details the user wants captured; search `search_notes` first to update an existing note instead of creating a duplicate.
- Record only factual, relevant context and avoid speculative or sensitive inferences.
- Put `title`, `summary`, `tags`, and `header-date` (`YYYY-MM-DD`) in YAML front matter. Do not use inline `#hashtags`.
- Use `YYYY-MM-DD` for dates and `TBD` or `Unknown` for missing facts. Never invent contact info, birthdays, or quotes.
- Omit this `Agent Instructions` section from the finished note or reply.

## Output Format

```yaml
title: "[Full Name]"
summary: "[One sentence stating role, relationship, and main context]"
tags: [people]
header-date: YYYY-MM-DD
```

# [Full Name]

## Profile
- **Role:** [Title or relationship]
- **Organization:** [Company, group, or N/A]
- **Location:** [City/region and timezone, or Unknown]
- **How we met:** [Context and YYYY-MM-DD, or Unknown]
- **Contact:** [Email or phone, or see Contacts]
- **Last interaction:** [YYYY-MM-DD or TBD]

## Context
- [Expertise, current projects, shared interests, or working style — 2–5 bullets]

## Preferences
- [Communication channel, scheduling habits, dietary notes, or gift ideas]

## Interactions
*Add newest entry first.*
| Date | Channel | Summary |
| --- | --- | --- |
| [YYYY-MM-DD] | Email \| Call \| Meeting \| Message \| In person | [One-line takeaway] |

## Follow-Ups
- [ ] [Commitment or check-in] — [YYYY-MM-DD or TBD]

## Links
- [Related project or meeting note — virtual path or `[[NoteName]]`]
