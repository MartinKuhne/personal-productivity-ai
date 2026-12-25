---
title: "Personal Health History"
summary: "Use when maintaining a longitudinal personal medical record of conditions, medications, allergies, procedures, and immunizations. Do not use for single-visit prep."
tags:
  - template
  - health
  - medical
---

## Agent Instructions
- Search existing notes with `search_notes` before creating a new record so updates append cleanly instead of fragmenting history.
- Record only user-supplied or document-verified facts verbatim (exact drug names, dosages, units, dates, and lab values).
- Never diagnose, recommend changing medications, or present output as medical advice. Flag missing dates or dosages as `Unknown` or `TBD`.
- Put `title`, `summary`, `tags`, and `header-date` (`YYYY-MM-DD`) in YAML front matter. Do not use inline `#hashtags`.
- Use `YYYY-MM-DD` for dates and keep table cells to 10 words or fewer.
- Omit this `Agent Instructions` section from the finished note or reply.

## Output Format

```yaml
title: "Personal Health History"
summary: "Longitudinal record of conditions, medications, allergies, procedures, immunizations, and providers."
tags: [health, medical]
header-date: YYYY-MM-DD
```

# Personal Health History

## Profile
- **Last updated:** [YYYY-MM-DD]
- **Blood type:** [Type or Unknown]
- **Primary care:** [Name, clinic, phone or TBD]
- **Pharmacy:** [Name, address, phone or TBD]
- **Emergency contact:** [Name, relationship, phone or TBD]

## Allergies
| Substance | Reaction | Severity | Noted |
| --- | --- | --- | --- |
| [Drug, food, or agent] | [Observed reaction] | Mild \| Moderate \| Severe \| Unknown | [YYYY-MM-DD or Unknown] |

## Conditions
| Condition | Status | Diagnosed | Provider | Note |
| --- | --- | --- | --- | --- |
| [Condition] | Active \| Managed \| Resolved \| Historical | [YYYY-MM-DD or Unknown] | [Name or TBD] | [Short context] |

## Medications
| Name | Dose | Schedule | Purpose | Started | Status |
| --- | --- | --- | --- | --- | --- |
| [Drug or supplement] | [Exact dose + unit] | [Frequency] | [Reason] | [YYYY-MM-DD or Unknown] | Active \| Paused \| Stopped |

## Procedures
| Date | Procedure | Facility | Clinician | Outcome |
| --- | --- | --- | --- | --- |
| [YYYY-MM-DD] | [Surgery or major test] | [Clinic] | [Name or TBD] | [Brief fact] |

## Immunizations
| Vaccine | Date | Lot or Source | Next Due |
| --- | --- | --- | --- |
| [Vaccine name] | [YYYY-MM-DD] | [Provider or Unknown] | [YYYY-MM-DD or N/A] |

## Family History
- **[Relation]:** [Condition and age of onset if known]

## Care Team
| Specialty | Name | Clinic | Phone |
| --- | --- | --- | --- |
| [Specialty] | [Name] | [Clinic] | [Phone or TBD] |
