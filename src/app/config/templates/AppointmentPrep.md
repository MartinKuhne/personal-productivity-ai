---
title: "Appointment Prep"
summary: "Use when preparing for and logging a doctor visit, contractor estimate, or legal, tax, or insurance appointment. Do not use for general team meetings."
tags:
  - template
  - appointment
  - admin
---

## Agent Instructions
- Search prior notes with `search_notes` and check `get_calendar` or `search_email` for the appointment time, location, and previous records.
- For medical visits, check `PersonalHealthHistory` with `search_notes` to pre-fill active conditions, medications, and allergies.
- Put `title`, `summary`, `tags`, and `header-date` (`YYYY-MM-DD`) in YAML front matter. Do not use inline `#hashtags`.
- Rank questions from highest to lowest priority. Keep table cells to 10 words or fewer.
- Mark unknown dates, times, numbers, or costs `TBD`. Never invent contact details, diagnoses, or quotes.
- Omit this `Agent Instructions` section from the finished note or reply.

## Output Format

```yaml
title: "Appointment: [Provider or Firm] — [YYYY-MM-DD]"
summary: "[One sentence stating purpose and outcome]"
tags: [appointment, admin]
header-date: YYYY-MM-DD
```

# Appointment: [Provider or Firm]

## Details
- **Date:** [YYYY-MM-DD]
- **Time:** [HH:MM TZ or TBD]
- **Location:** [Address, phone, or video link]
- **Participant:** [Name and role]
- **Purpose:** [Single sentence]
- **Status:** Planned | Completed | Rescheduled | Cancelled

## Background Facts
- [Relevant history, symptom timeline, policy number, or quote baseline — 3–6 bullets]

## Documents to Bring
- [ ] [ID, form, photo, record, or prior estimate]

## Questions
| Priority | Question | Answer |
| --- | --- | --- |
| 1 | [Most important question] | [TBD until visit] |
| 2 | [Second question] | [TBD until visit] |

## Outcome
- [Record findings, estimates, advice, or commitments made during the visit. Leave `TBD` before the appointment.]

## Next Steps
- [ ] [Action] — [Owner] — [YYYY-MM-DD or TBD]
- **Follow-up date:** [YYYY-MM-DD or TBD]
