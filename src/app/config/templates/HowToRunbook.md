---
title: "How-To Runbook"
summary: "Use when writing a repeatable step-by-step procedure, setup guide, or maintenance checklist. Do not use for diagnosing an active unknown failure."
tags:
  - template
  - runbook
  - procedure
---

## Agent Instructions
- Search `search_notes` first to avoid duplicating an existing procedure and to link related asset or troubleshooting notes.
- Write every step as a numbered, single-action command starting with an imperative verb.
- Include exact commands, paths, settings, or quantities verbatim; mark unverified details `TBD`.
- Put `title`, `summary`, `tags`, and `header-date` (`YYYY-MM-DD`) in YAML front matter. Do not use inline `#hashtags`.
- State a concrete verification check so the reader can prove the procedure succeeded.
- Omit this `Agent Instructions` section from the finished note or reply.

## Output Format

```yaml
title: "How To: [Task Name]"
summary: "[One sentence stating the outcome and when to run this procedure]"
tags: [runbook, howto]
header-date: YYYY-MM-DD
```

# How To: [Task Name]

## Overview
- **Goal:** [Expected end state in one sentence]
- **Frequency:** One-time | As needed | Weekly | Monthly | Quarterly | Annual
- **Estimated time:** [Duration]
- **Last verified:** [YYYY-MM-DD or TBD]

## Prerequisites
- [Required tool, permission, part, backup, or prior state]

## Warnings
*Omit if the procedure carries no risk of data loss, injury, or cost.*
- [Irreversible step or safety caution]

## Steps
1. **[Action verb + target]:** [Exact instruction or command]
2. **[Action verb + target]:** [Exact instruction or command]
3. **[Action verb + target]:** [Exact instruction or command]

## Verification
- [Check or command proving the task worked]
- **Expected result:** [Observable output or state]

## Rollback
*Omit if not reversible.*
1. [How to undo changes safely]

## Pitfalls
- **[Symptom]:** [Cause and quick fix]
