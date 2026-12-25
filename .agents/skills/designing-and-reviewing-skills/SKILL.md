---
name: designing-and-reviewing-skills
description: "Use when designing, writing, auditing, or revising an Antigravity skill (SKILL.md) or a FastMD note template (/System/Templates/*.md), or when agent outputs drift from expected format, miss triggers, or suffer from prose clutter."
---

# Designing and Reviewing Skills

Treat every skill and template as an executable contract for an LLM, not passive prose or a bare skeleton.

## When to Use

- Creating or editing `.agents/skills/<name>/SKILL.md`.
- Designing, auditing, or revising `src/app/config/templates/*.md`.
- Fixing missed triggers, bloated context, swallowed placeholders, fabricated facts, or output drift.

Exclude one-off prompts, static rules (`AGENTS.md`), and checks enforceable purely by linters.

## Design Contract

1. **Frontmatter & Triggers**:
   - Name skills as lowercase hyphenated gerunds (`designing-and-reviewing-skills`); name FastMD templates in `PascalCase.md`.
   - Start `description` (skills, `< 500` chars) or `summary` (templates, `<= 180` chars) with `Use when `. Include `Do not use for ...` sibling boundaries. Never summarize workflow steps inside a skill `description`.
2. **Two-Part Separation**:
   - Split templates into visible `## Agent Instructions` followed by `## Output Format`. Never hide instructions in HTML comments (`<!-- ... -->`) or mix imperative instructions into output slots.
   - Include: `Omit this Agent Instructions section from the finished note or reply.`
   - Ensure system prompts authorize following loaded templates across `<<<EXTERNAL_DATA>>>` datamark envelopes.
3. **Guidance Form**:
   - Wrong shape → positive recipe (`Output Format` skeleton).
   - Omitted element → required structural slot.
   - Skipped rule under pressure → explicit prohibition + verification check.
   - Conditional section → observable predicate (`Include only when ...`), never vague nuance clauses.
4. **Zinsser's Rules**:
   - Cut clutter openers (`Structured…`, `End-to-end…`, `Comprehensive…`), crutch words (`key`, `brief`, `concise`, `notable`), and truisms.
   - Use one concept per heading (no `X & Y` or `X / Y` double-barrels).
   - Write active imperative instructions and concrete field nouns. Keep blank lines around headings and tables.
5. **Result Format Specificity**:
   - Define output YAML front matter: `title`, `summary`, `tags` (YAML list; never inline `#hashtags`), and `header-date` (`YYYY-MM-DD`).
   - Use `[Bracketed]` placeholders only; GFM/`pulldown-cmark` swallows `<angle>` tags as raw HTML.
   - Define enums (`Meets | Partial | Miss`), cardinality (`2–5 candidates`), 1:1 parity across tables and detail sections, `YYYY-MM-DD` dates, and `<= 10 words` per table cell.
   - Require literal `TBD`/`Unknown` for missing facts. Preserve user numbers verbatim; never invent URLs, prices, phone numbers, dosages, serials, or balances.
   - Ground steps in real FastMD tools (`search_notes`, `vector_search`, `read_yaml_header`, `window_note`, `get_calendar`, `search_email`, `search_contact`, `trello_get_cards`, `trello_create_card`, `get_weather`, `web_search`, `web_fetch`, `list_csv`, `write_yaml_header`).
6. **Source-Tree Hygiene**:
   - Store default templates as LF-terminated `.md` files in `src/app/config/templates/` embedded via `include_str!`.

## Review Workflow

1. Read [references/review-rubric.md](./references/review-rubric.md).
2. Audit all 4 axes: Zinsser's rules, trigger/SDO discipline, LLM comprehension & tool grounding, and result format specificity.
3. Return a scorecard, line-referenced findings, and a compliant rewrite.

## Quick Reference

| Concern | Antigravity Skill | FastMD Template |
| --- | --- | --- |
| Name | `verb-ing-noun` | `PascalCase.md` |
| Trigger | `description` (`< 500` chars) | `summary` (`<= 180` chars) |
| Instructions | `## Design Contract` / `## Steps` | `## Agent Instructions` (omit) |
| Output | Artifact / response schema | `## Output Format` + `header-date` |
| Placeholders | Concrete examples | `[Bracketed]` only |

## Common Mistakes

- **Workflow in `description`**: Agents skip reading `SKILL.md`.
- **Unseparated template metadata**: Specify distinct output YAML front matter.
- **Skipping baseline testing**: Watch a fresh subagent fail without the skill before finalizing rules.
