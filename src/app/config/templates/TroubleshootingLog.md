---
title: "Troubleshooting Log"
summary: "Use when diagnosing an active or recurring technical, home, or billing problem across hypotheses, tests, and root cause. Do not use for known repeatable procedures."
tags:
  - template
  - troubleshooting
  - log
---

## Agent Instructions
- Search `search_notes` and `search_email` first for prior incidents, ticket numbers, warranty info, or related `AssetRecord` notes.
- Keep events in chronological order with `YYYY-MM-DD` (and `HH:MM` when relevant). Quote exact error messages, codes, and ticket IDs verbatim.
- Separate observed facts from hypotheses. Never fabricate root causes, fixes, or support commitments; use `TBD` or `Unknown`.
- Put `title`, `summary`, `tags`, and `header-date` (`YYYY-MM-DD`) in YAML front matter. Do not use inline `#hashtags`.
- Keep table cells to 10 words or fewer. Omit this `Agent Instructions` section from the finished note or reply.

## Output Format

```yaml
title: "Issue: [Short Symptom]"
summary: "[One sentence stating the affected system, status, and root cause if known]"
tags: [troubleshooting, log]
header-date: YYYY-MM-DD
```

# Issue: [Short Symptom]

## Status
- **State:** Open | Investigating | Waiting on vendor | Resolved | Won't fix
- **Affected item:** [Device, service, account, or asset link]
- **First observed:** [YYYY-MM-DD]
- **Resolved:** [YYYY-MM-DD or TBD]
- **External tickets:** [Case/ticket # and provider, or None]

## Symptom
- **Expected:** [Normal behavior]
- **Actual:** [Observed failure]
- **Exact error:** `[Verbatim code or message, or None]`
- **Impact:** [What is blocked or degraded]

## Environment
- [Version, OS, serial/account ID, or recent change before onset]

## Timeline
- **[YYYY-MM-DD HH:MM]:** [Observed event or change]

## Hypotheses
| Hypothesis | Test Performed | Result | Status |
| --- | --- | --- | --- |
| [Possible cause] | [Exact check] | [Observed output] | Confirmed \| Ruled out \| Open |

## Root Cause
- [Confirmed cause, or `Unknown` while investigating]

## Resolution
- [Exact steps that fixed or mitigated the issue, or `TBD`]

## Prevention
- [ ] [Follow-up check, backup, or link to new `HowToRunbook`] — [YYYY-MM-DD or TBD]
