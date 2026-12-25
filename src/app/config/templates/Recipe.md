---
title: "Recipe"
summary: "Use when recording or adapting a single dish with yield, timing, measured ingredients, cooking steps, and variations. Do not use for weekly meal schedules."
tags:
  - template
  - recipe
  - cooking
---

## Agent Instructions
- Search saved recipes with `search_notes` before creating a duplicate or when adapting an existing dish.
- List every ingredient with exact numeric quantity and unit; group by component when a dish has separate parts (for example, sauce and filling).
- Order ingredients to match the order used in `Steps`. Give explicit temperatures (with unit), pan sizes, and visual doneness cues.
- Put `title`, `summary`, `tags`, and `header-date` (`YYYY-MM-DD`) in YAML front matter (always include `recipe` in `tags`). Do not use inline `#hashtags`.
- Mark unverified timings, yields, or nutrition values `TBD`; never invent dietary claims or source links.
- Omit this `Agent Instructions` section from the finished note or reply.

## Output Format

```yaml
title: "[Dish Name]"
summary: "[One sentence describing dish style, main ingredients, and active time]"
tags: [recipe, cooking]
header-date: YYYY-MM-DD
```

# [Dish Name]

## Overview
- **Servings:** [Yield]
- **Prep time:** [Minutes]
- **Cook time:** [Minutes]
- **Total time:** [Minutes]
- **Difficulty:** Easy | Medium | Hard
- **Equipment:** [Essential pan, pot, appliance, or tool]
- **Source:** [URL, book/page, or personal adaptation]

## Ingredients
*Add a subheading per component if needed (for example, `### Sauce`).*
- [Quantity and unit] [Ingredient] ([prep note, e.g., finely diced])

## Steps
1. **[Action]:** [Instruction with heat level, temperature, timing, and visual cue]
2. **[Action]:** [Instruction with heat level, temperature, timing, and visual cue]
3. **[Action]:** [Instruction with heat level, temperature, timing, and visual cue]

## Storage
- **Fridge:** [Max days and container note]
- **Freezer:** [Suitable yes/no; max months; reheat method]

## Variations
- [Tested swap, dietary adjustment, or flavor tweak]

## Notes
- [Dated cooking log, e.g., `YYYY-MM-DD`: adjustment made and result]
