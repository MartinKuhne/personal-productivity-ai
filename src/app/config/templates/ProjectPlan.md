---
title: "Project Plan"
summary: "Use when organizing a multi-step personal, home, or work project from goal through milestones, tasks, and progress log."
tags:
  - template
  - project
  - planning
---

## Agent Instructions
- Search related notes with `search_notes` or `list_notes_by_tag` to connect research, budgets, decisions, or assets.
- Check `get_calendar` when scheduling milestones around real deadlines or events. Offer `trello_create_card` only if the user asks to track tasks in Trello.
- Put `title`, `summary`, `tags`, and `header-date` (`YYYY-MM-DD`) in YAML front matter. Do not use inline `#hashtags`.
- Give every task an owner (or `Me`) and due date (`YYYY-MM-DD` or `TBD`). Keep table cells to 10 words or fewer.
- Mark unknown costs, dependencies, or dates `TBD`.
- Omit this `Agent Instructions` section from the finished note or reply.

## Output Format

```yaml
title: "Project: [Name]"
summary: "[One sentence stating the deliverable, target date, and status]"
tags: [project, planning]
header-date: YYYY-MM-DD
```

# Project: [Name]

## Overview
- **Goal:** [Specific outcome that defines completion]
- **Status:** Planning | Active | Blocked | On hold | Done
- **Owner:** [Name]
- **Target completion:** [YYYY-MM-DD or TBD]
- **Budget:** [Amount and currency, or N/A]

## Scope
- **Included:** [Deliverables committed]
- **Excluded:** [Work intentionally left out]
- **Success criteria:** [Observable check proving done]

## Milestones
| Milestone | Target Date | Status | Dependency |
| --- | --- | --- | --- |
| [Milestone 1] | [YYYY-MM-DD or TBD] | Open \| In progress \| Done \| Blocked | [Blocker or None] |

## Tasks
- [ ] [Next concrete action] — [Owner] — [YYYY-MM-DD or TBD]

## Risks
| Risk | Likelihood | Impact | Mitigation |
| --- | --- | --- | --- |
| [Risk] | Low \| Med \| High | Low \| Med \| High | [Concrete action] |

## Log
*Newest entry first.*
- **[YYYY-MM-DD]:** [Progress, blocker, or scope change]

## Links
- [Related note path, URL, or Trello board]
