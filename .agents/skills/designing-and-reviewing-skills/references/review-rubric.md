# Skill & Template Review Rubric

Companion reference for `designing-and-reviewing-skills`. Use this checklist when auditing an Antigravity `SKILL.md` or a FastMD `/System/Templates/*.md` file.

## 1. Four-Axis Audit Checklist

### Axis A — Zinsser's Rules (Clarity, Simplicity, Unity)
- [ ] Opens without clutter (`Structured…`, `End-to-end…`, `Comprehensive…`).
- [ ] Avoids crutch adjectives (`key`, `brief`, `concise`, `notable`) and pleonasms (`brief, concise`).
- [ ] Every heading names **one concept** (no `X & Y`, `X / Y`, or `X, Y & Z` double-barrels).
- [ ] Every heading delivers what its title promises (no missing `Next Steps` inside `Recommendation & Next Steps`).
- [ ] Consistent voice: imperative verbs in instructions; concrete nouns in output fields.
- [ ] Cuts generic truisms (e.g., `"Weather-appropriate clothing"`).
- [ ] Clean Markdown spacing: blank lines before/after headings and tables.

### Axis B — Trigger & Progressive Disclosure Discipline (SDO)
- [ ] Antigravity skill `name` uses lowercase letters, numbers, and hyphens (prefer gerund form).
- [ ] FastMD template filename uses `PascalCase.md`.
- [ ] `description` (skill) or `summary` (template) starts with `Use when ` and states **when to trigger**, never summarizing workflow steps.
- [ ] Includes explicit `Do not use for ...` scope boundaries against sibling skills or templates.
- [ ] Length fits budget: FastMD template `summary` `<= 180` chars; Antigravity skill `description` `< 500` chars.
- [ ] Heavy reference material sits in `references/` rather than bloating `SKILL.md`.

### Axis C — LLM Comprehension & Tool Grounding
- [ ] FastMD templates separate `## Agent Instructions` (before) from `## Output Format` (after).
- [ ] Instructions live in visible Markdown headings, not inside HTML comments (`<!-- ... -->`).
- [ ] Explicitly states: `Omit this Agent Instructions section from the finished note or reply.`
- [ ] Names real FastMD tools where applicable:
  - Knowledge/notes: `search_notes`, `vector_search`, `read_yaml_header`, `window_note`, `read_tags`, `list_notes_by_tag`, `write_yaml_header`
  - Personal state: `get_calendar`, `search_email`, `search_contact`, `trello_get_cards`, `trello_create_card`, `list_csv`
  - External facts: `web_search`, `web_fetch`, `get_weather`
- [ ] System prompt injection (`build_templates_system_prompt` in `src/app/agent/prompts.rs`) authorizes following loaded templates returned inside `<<<EXTERNAL_DATA>>>` datamark envelopes.
- [ ] Conditional sections key on observable predicates (`Include only when comparing competing approaches`).
- [ ] Domain guardrails for health/finance templates: preserve user numbers verbatim, label projection assumptions `[Assumption]`, avoid medical/financial advice presented as professional counsel.

### Axis D — Result Format Specificity
- [ ] Specifies output YAML front matter using FastMD's exact schema: `title`, `summary`, `tags` (YAML list), and `header-date` (`YYYY-MM-DD`).
- [ ] Uses **no inline `#hashtags`** in note bodies (FastMD indexes YAML `tags:` via `read_tags` and `list_notes_by_tag`).
- [ ] Uses `[Bracketed]` placeholders only; zero `<angle>` placeholders that GFM/`pulldown-cmark` swallows as raw HTML tags.
- [ ] Defines explicit enums for status/verdict columns (e.g., `Booked | Reserved | To book | N/A`, `Meets | Partial | Miss`, `Recommended | Runner-up | Eliminated`).
- [ ] Defines cardinality bounds (`2–5 candidates`, `3–7 top-level sections`) and 1:1 parity across comparison tables and deep-dive subsections.
- [ ] Standardizes dates to `YYYY-MM-DD` and currency/cadence in budgets and pricing (e.g., `$12/user/mo` vs. `$49 one-time`).
- [ ] Caps table cells at `<= 10 words`.
- [ ] Defines literal `TBD` or `Unknown` sentinels for missing/unverified facts; forbids fabricating URLs, prices, confirmation numbers, phone numbers, dosages, serial numbers, or balances.

## 2. Match Guidance Form to Failure Mode

| Failure Mode | Right Form | Wrong Form |
| --- | --- | --- |
| Skips a rule under pressure | Explicit prohibition + verification check | Soft advice (`"prefer…"`, `"consider…"`) |
| Wrong output shape | Positive recipe / exact `Output Format` skeleton | List of `"don't do X"` prohibitions |
| Omits a required element | Structural required field/slot in `Output Format` | Prose reminder elsewhere in the file |
| Unneeded conditional section | Observable predicate (`Include only when …`) | Unconditional rule + vague nuance clause |

## 3. Before / After Examples (From FastMD Audits)

### YAML `summary` Triggering
- **Before:** `summary: "Structured end-to-end evaluation template for comparing software, tools, and key alternatives."`
- **After:** `summary: "Use when comparing commercial products, tools, or services to make a purchase or adoption choice. Do not use for general topic research."`

### Placeholders (GFM HTML-Tag Safety)
- **Before:** `# Software Evaluation: <Tool Category>` *(swallowed as raw HTML if left unfilled)*
- **After:** `# Product Research: [Category or Decision]`

### Instructions vs. Output Separation
- **Before:** Mixing `- State the core goal in a brief, concise sentence.` inside `# Overview` alongside `- **Budget:** <Budget>`, or hiding instructions inside `<!-- ... -->`.
- **After:** Separate `## Agent Instructions` (with `Omit this Agent Instructions section from the finished note or reply.`) followed by `## Output Format` containing an output YAML block and clean skeleton.

### FastMD Front Matter & Tags
- **Before:** `date: "<YYYY-MM-DD>"` in YAML plus `- **Tags:** #software #evaluation` in body.
- **After:** `header-date: YYYY-MM-DD` and `tags: [research, product]` in YAML front matter only.

## 4. Verification Protocol

### Static Invariants
Run automated checks against every template file:
1. Valid YAML front matter parses cleanly (`title`, `summary`, non-empty `tags` list).
2. `summary` starts with `"Use when "` and is `<= 180` chars.
3. Body contains `## Agent Instructions` before `## Output Format`.
4. `## Agent Instructions` contains `Omit this \`Agent Instructions\` section`.
5. Zero angle-bracket placeholders matching `<[A-Za-z][^>]*>`.
6. LF-only line endings (`\n`, zero `\r`).
7. Exact 1:1 registration between `src/app/config/templates/*.md` and `default_templates()` (`include_str!`).

### Behavioral TDD (RED / GREEN)
1. **RED:** Give a fresh subagent a realistic task or flawed draft **without** the skill. Record exact failures (e.g., missed `<angle>` collisions, kept `date:` instead of `header-date:`, put instructions in HTML comments, skipped tool grounding).
2. **GREEN:** Write or tighten the skill, then run a fresh subagent **with** the skill on the exact same input. Confirm all 4 axes are caught and fixed consistently.
3. **REFACTOR:** If any loophole remains, tighten the guidance form (structural slot, positive recipe, or explicit prohibition) and re-run GREEN.
