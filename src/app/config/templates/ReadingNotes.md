---
title: "Reading Notes"
summary: "Use when capturing takeaways, quotes, and personal reactions from a book, article, podcast, or talk. Do not use for objective reference-file index cards."
tags:
  - template
  - reading
  - notes
---

## Agent Instructions
- Search `search_notes` first to avoid duplicating notes on the same work and to link related concepts or research notes.
- Preserve direct quotes verbatim with exact page, chapter, or timestamp citations. Never paraphrase inside quotation marks or invent quotes.
- Separate the author's claims from the reader's reactions and critiques.
- Put `title`, `summary`, `tags`, and `header-date` (`YYYY-MM-DD`) in YAML front matter. Do not use inline `#hashtags`.
- Use `YYYY-MM-DD` for dates and `Unknown` for missing bibliographic details.
- Omit this `Agent Instructions` section from the finished note or reply.

## Output Format

```yaml
title: "Notes: [Work Title]"
summary: "[One sentence capturing the central argument and personal verdict]"
tags: [reading, notes]
header-date: YYYY-MM-DD
```

# Notes: [Work Title]

## Source
- **Title:** [Exact title]
- **Author:** [Name(s) or Unknown]
- **Format:** Book | Article | Essay | Podcast | Talk | Video | Paper
- **Published:** [YYYY-MM-DD or YYYY or Unknown]
- **Link:** [URL or virtual path, or N/A]
- **Finished:** [YYYY-MM-DD or In progress]
- **Rating:** [1–5 or N/A]

## Thesis
- [1–3 sentences stating the author's main claim in your own words.]

## Takeaways
*3–7 bullets; keep each point to 1–2 sentences.*
- [Idea and why it matters]

## Quotes
*Include page, chapter, or timestamp when known.*
> "[Exact verbatim quote]" — [p. N / Ch. N / MM:SS]

## Critique
- **Strongest point:** [What holds up best and why]
- **Weakest point:** [Blind spot, unsupported leap, or disagreement]

## Application
- [How this changes a habit, belief, project, or future decision — or `None`]

## Related Notes
- [Exact note path or `[[NoteName]]`] — [Connection]
