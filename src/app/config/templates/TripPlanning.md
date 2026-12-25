---
title: "Trip Planning"
summary: "Use when planning travel dates, bookings, day-by-day itineraries, trip budgets, packing, and emergency contacts."
tags:
  - template
  - travel
  - planning
---

## Agent Instructions
- Check `search_notes`, `get_calendar`, and `search_email` first for dates, flight/hotel confirmations, and traveler preferences.
- Call `get_weather` when trip dates are close enough for a forecast; otherwise note seasonal averages only if verified via `web_search`.
- Write one `### Day N` subsection per travel day, dated `YYYY-MM-DD`. Put all budget numbers inside `Budget` only—do not duplicate them in `Overview`.
- Never fabricate confirmation numbers, addresses, phone numbers, visa rules, or embassy details. Use `TBD` for any unconfirmed item.
- Tailor `Packing` to the destination, season, and planned activities; omit generic filler items.
- Put `title`, `summary`, `tags`, and `header-date` (`YYYY-MM-DD`) in YAML front matter. Do not use inline `#hashtags`.
- Keep table cells to 10 words or fewer. Omit this `Agent Instructions` section from the finished note or reply.

## Output Format

```yaml
title: "Trip: [Destination] — [YYYY-MM-DD]"
summary: "[One sentence stating destination, dates, travelers, and trip purpose]"
tags: [travel, planning]
header-date: YYYY-MM-DD
```

# Trip: [Destination]

## Overview
- **Destinations:** [City, region, country]
- **Dates:** [YYYY-MM-DD to YYYY-MM-DD] ([N] nights)
- **Travelers:** [Names or count]
- **Pace:** Relaxed | Balanced | Packed
- **Goals:** [Top 2–3 experiences]
- **Documents:** [Passport, visa, insurance, driver's license status]
- **Connectivity:** [Transit pass, eSIM/roaming, local apps]

## Bookings
| Category | Provider | Confirmation | Dates | Status |
| --- | --- | --- | --- | --- |
| Flights | [Carrier or TBD] | [# or TBD] | [YYYY-MM-DD] | Booked \| Reserved \| To book \| N/A |
| Lodging | [Property or TBD] | [# or TBD] | [YYYY-MM-DD] | Booked \| Reserved \| To book \| N/A |
| Ground | [Rental/rail or TBD] | [# or TBD] | [YYYY-MM-DD] | Booked \| Reserved \| To book \| N/A |
| Tickets | [Tour/event or TBD] | [# or TBD] | [YYYY-MM-DD] | Booked \| Reserved \| To book \| N/A |

## Itinerary
*Create one subsection per trip day, dated `YYYY-MM-DD`.*

### Day 1 — [YYYY-MM-DD] — [Area]
- **Morning:** [Activity or transit]
- **Afternoon:** [Activity]
- **Evening:** [Activity or dinner]
- **Logistics:** [Reservation window, buffer, or transit duration]

## Dining
- **[Restaurant]** — [Neighborhood] — [Reservation: Required | Recommended | Walk-in]

## Backups
- **[Weather or closure trigger]:** [Indoor or alternate option]

## Budget
*Target total: [Amount and currency]. Use `—` in `Actual` until spent.*
| Category | Planned | Actual | Note |
| --- | --- | --- | --- |
| Transport | [Amount] | [Amount or —] | [Short note] |
| Lodging | [Amount] | [Amount or —] | [Short note] |
| Food | [Amount] | [Amount or —] | [Short note] |
| Activities | [Amount] | [Amount or —] | [Short note] |
| Misc | [Amount] | [Amount or —] | [Short note] |
| **Total** | [Sum] | [Sum or —] | — |

## Packing
*Tailor items to destination, season, and activities.*
- [ ] [Specific item or pre-trip task]

## Emergency Contacts
- **Local emergency:** [Verified number or TBD]
- **Embassy:** [Address and phone or TBD]
- **Insurance hotline:** [Policy # and phone or TBD]
- **Lodging:** [Address and phone or TBD]
- **Home contact:** [Name and phone or TBD]
