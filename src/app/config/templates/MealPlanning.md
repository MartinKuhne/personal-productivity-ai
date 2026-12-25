---
title: "Meal Planning"
summary: "Use when planning a multi-day or weekly meal schedule with prep tasks and a grouped grocery list. Do not use for a single dish recipe."
tags:
  - template
  - meal-planning
  - cooking
---

## Agent Instructions
- Search saved recipes with `search_notes` or `list_notes_by_tag` (`recipe`) before inventing new dishes.
- Check `get_calendar` for busy evenings, travel, or dinners out before assigning time-intensive meals.
- Consolidate duplicate ingredients across meals into exact combined quantities in `Groceries`.
- Put `title`, `summary`, `tags`, and `header-date` (`YYYY-MM-DD`) in YAML front matter. Do not use inline `#hashtags`.
- Keep table cells to 10 words or fewer. Use `YYYY-MM-DD` for dates and `TBD` for undecided slots.
- Omit this `Agent Instructions` section from the finished note or reply.

## Output Format

```yaml
title: "Meal Plan: [Week of YYYY-MM-DD]"
summary: "[One sentence noting date range, household size, and dietary focus]"
tags: [meal-plan, cooking]
header-date: YYYY-MM-DD
```

# Meal Plan: [Week of YYYY-MM-DD]

## Overview
- **Dates:** [YYYY-MM-DD to YYYY-MM-DD]
- **Servings per meal:** [Count]
- **Constraints:** [Dietary limits, budget, equipment, or busy nights]
- **Leftover strategy:** [Which dinners double as next-day lunches]

## Schedule
| Date | Breakfast | Lunch | Dinner | Prep Note |
| --- | --- | --- | --- | --- |
| [YYYY-MM-DD] | [Meal or TBD] | [Meal or Leftovers] | [Meal — `[[Recipe]]`] | [Thaw / marinate / fast] |

## Prep Tasks
- [ ] [Day] — [Batch task, e.g., chop vegetables or cook grains] — [Est. minutes]

## Groceries
*Group by store aisle; check pantry first and omit items already on hand.*

### Produce
- [ ] [Ingredient] — [Total quantity and unit]

### Protein
- [ ] [Ingredient] — [Total quantity and unit]

### Dairy
- [ ] [Ingredient] — [Total quantity and unit]

### Pantry
- [ ] [Ingredient] — [Total quantity and unit]

## Notes
- [Substitutions, waste-reduction ideas, or recipes to repeat]
