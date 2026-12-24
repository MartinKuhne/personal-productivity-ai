---
title: "Document Indexing"
summary: "Use when creating an objective catalog card for a PDF, report, contract, or reference document. Do not use for subjective book or talk reflections."
tags:
  - template
  - indexing
  - knowledge-base
---

## Agent Instructions
- Read metadata with `read_yaml_header` when available; read long documents in chunks using `window_note` instead of loading everything at once.
- Check existing tags via `read_tags` so new tags match the library taxonomy.
- Put `title`, `summary`, `tags`, and `header-date` (`YYYY-MM-DD`) in YAML front matter. Do not place inline `#hashtags` in the note body.
- Stay strictly objective: record what the document says, not personal opinions. Use `Unknown` for missing metadata and never fabricate dates, authors, or citations.
- Keep table cells to 10 words or fewer. Use virtual paths for workspace links and `[[NoteName]]` for wiki links where exact names exist.
- Omit this `Agent Instructions` section from the finished note or reply.

## Output Format

```yaml
title: "Index: [Document Title]"
summary: "[One sentence stating document type, scope, and main subject]"
tags: [index, reference]
header-date: YYYY-MM-DD
```

# Index: [Document Title]

## Provenance
- **Source title:** [Exact original title]
- **Author:** [Name, organization, or Unknown]
- **Source date:** [YYYY-MM-DD or Unknown]
- **Document type:** Report | Spec | Contract | Manual | Article | Record | Other
- **Location:** [Virtual path, URL, or archive ID]
- **Indexed date:** [YYYY-MM-DD]

## Abstract
- [2–5 neutral sentences summarizing what the document covers and who it applies to.]

## Outline
*Include 3–7 top-level sections.*
1. **[Section heading]** — [One-sentence summary]
2. **[Section heading]** — [One-sentence summary]
3. **[Section heading]** — [One-sentence summary]

## Entities
*Omit unused rows. Cite page or section number when available.*
| Kind | Value | Location | Significance |
| --- | --- | --- | --- |
| Person \| Org \| Date \| Metric \| Term | [Exact value] | [p. N or Sec N] | [Short note] |

## Action Items
*Omit this section when the document contains none.*
- [ ] [Task] — [Owner or TBD] — [YYYY-MM-DD or TBD]

## Cross-References
- [Exact note path or `[[NoteName]]`] — [How it relates]

## Keywords
- [Comma-separated synonyms, acronyms, codes, and search terms]
