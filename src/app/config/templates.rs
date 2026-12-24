//! Default system note templates and seeding helpers for `<system_root>/Templates`.
//!
//! Unit tests live in the sibling `templates_tests.rs` sidecar.

use std::io;
use std::path::Path;

/// Directory name under the system library root that stores note templates.
pub const TEMPLATES_DIR_NAME: &str = "Templates";

/// Sentinel filename placed in system folders so empty directories stay visible in the tree.
pub const KEEP_FILE_NAME: &str = ".keep";

/// Default filename for the knowledge research template.
pub const KNOWLEDGE_RESEARCH_TEMPLATE_NAME: &str = "KnowledgeResearch.md";

/// Default Markdown content (with YAML front matter) for the knowledge research template.
pub const KNOWLEDGE_RESEARCH_TEMPLATE_CONTENT: &str = r#"---
title: "Knowledge Research"
summary: "Structured synthesis for deep-dive topic research, key concepts, evidence comparisons, caveats, and open questions."
tags:
  - template
  - research
  - knowledge
---

# Knowledge Research: <Topic>

## Executive Summary / Thesis
- State the core conclusion or thesis in 2–4 concise sentences.
- Highlight the most important takeaway for quick recall.

## Scope & Guiding Questions
- **In scope:** <Define boundaries, timeframe, or domain>
- **Out of scope:** <Note excluded topics>
- **Guiding questions:**
  1. <Question 1>
  2. <Question 2>
  3. <Question 3>

## Key Concepts & Findings
### <Concept or Theme 1>
- Core definition or mechanism.
- Key findings and supporting context.

### <Concept or Theme 2>
- Core definition or mechanism.
- Key findings and supporting context.

## Evidence & Comparisons
| Dimension | <Option / Perspective A> | <Option / Perspective B> | Notes |
| --- | --- | --- | --- |
| Strength of evidence | | | |
| Key advantages | | | |
| Limitations | | | |

## Caveats & Counterarguments
- Note conflicting findings, edge cases, methodological limits, or assumptions that could invalidate the thesis.

## Takeaways
- <Actionable insight or synthesis point 1>
- <Actionable insight or synthesis point 2>
- <Actionable insight or synthesis point 3>

## Open Questions
- [ ] <Unresolved question or follow-up investigation 1>
- [ ] <Unresolved question or follow-up investigation 2>

## Sources
- [<Source title>](<URL or citation>) — <brief note on relevance/credibility>
"#;

/// Default filename for the product research template.
pub const PRODUCT_RESEARCH_TEMPLATE_NAME: &str = "ProductResearch.md";

/// Default Markdown content (with YAML front matter) for the product research template.
pub const PRODUCT_RESEARCH_TEMPLATE_CONTENT: &str = r#"---
title: "Product Research"
summary: "Structured evaluation template for comparing products or tools with requirements, matrix, total cost, and recommendation."
tags:
  - template
  - research
  - product
---

# Product Research: <Product Category / Decision>

## Goal, Requirements & Constraints
- **Goal:** <What problem must this product solve?>
- **Must-have requirements:**
  - <Requirement 1>
  - <Requirement 2>
- **Nice-to-have features:**
  - <Preference 1>
- **Constraints:** <Budget ceiling, compatibility, timeline, privacy, region, etc.>

## Comparison Matrix
| Candidate | Price | Core Fit | Reliability / Support | Key Trade-off | Verdict |
| --- | --- | --- | --- | --- | --- |
| <Candidate A> | | | | | |
| <Candidate B> | | | | | |
| <Candidate C> | | | | | |

## Candidate Deep-Dives
### <Candidate A>
- **Overview:** <Brief summary>
- **Pros:**
  - <Pro 1>
- **Cons:**
  - <Con 1>
- **Notable user feedback:** <Recurring praise or complaints>

### <Candidate B>
- **Overview:** <Brief summary>
- **Pros:**
  - <Pro 1>
- **Cons:**
  - <Con 1>
- **Notable user feedback:** <Recurring praise or complaints>

## Total Cost & Reliability
- **Upfront cost:** <Hardware, license, shipping, setup>
- **Ongoing cost:** <Subscriptions, consumables, maintenance>
- **Warranty, longevity & support:** <Track record, repairability, return policy>
- **Hidden costs / risks:** <Lock-in, migration effort, accessories>

## Recommendation & Next Steps
- **Recommended option:** <Winner and concise rationale>
- **Runner-up / fallback:** <Alternative and when to choose it>
- **Next steps:**
  - [ ] <Verification step, trial, or purchase action>
  - [ ] <Follow-up check date or decision owner>

## Sources
- [<Review / spec / vendor page>](<URL>) — <date or key datum>
"#;

/// Default filename for the trip planning template.
pub const TRIP_PLANNING_TEMPLATE_NAME: &str = "TripPlanning.md";

/// Default Markdown content (with YAML front matter) for the trip planning template.
pub const TRIP_PLANNING_TEMPLATE_CONTENT: &str = r#"---
title: "Trip Planning"
summary: "End-to-end travel plan covering goals, bookings, day-by-day itinerary, dining and backups, budget, packing, and emergencies."
tags:
  - template
  - travel
  - planning
---

# Trip Plan: <Destination>

## Overview, Goals & Budget
- **Destination(s):** <City / Region / Country>
- **Dates:** <Start Date> – <End Date> (<N> nights)
- **Travelers:** <Names / headcount>
- **Trip goals & pace:** <Relaxed / balanced / packed; key experiences>
- **Target budget:** <Total amount & currency>

## Bookings & Logistics
| Category | Provider / Location | Confirmation # | Dates / Times | Status |
| --- | --- | --- | --- | --- |
| Flights / Transit | | | | |
| Lodging | | | | |
| Ground transport / Rental | | | | |
| Key tickets / Tours | | | | |

- **Entry & documentation:** <Passport validity, visas, travel insurance, driver's license>
- **Local transit & connectivity:** <Transit pass, eSIM/roaming, rideshare apps>

## Day-by-Day Itinerary
### Day 1 — <Date> (<Area / Theme>)
- **Morning:** <Activity / travel>
- **Afternoon:** <Activity>
- **Evening:** <Activity / dinner>
- **Notes / Transit:** <Buffers, booking windows, travel time>

### Day 2 — <Date> (<Area / Theme>)
- **Morning:** <Activity>
- **Afternoon:** <Activity>
- **Evening:** <Activity>
- **Notes / Transit:** <Buffers, booking windows, travel time>

## Dining, Activities & Backups
- **Must-try dining:** <Restaurant — neighborhood — reservation needed?>
- **Optional activities:** <Ideas to swap in if ahead of schedule>
- **Weather / closure backups:** <Indoor alternatives or alternate days>

## Budget Breakdown
| Category | Planned | Actual | Notes |
| --- | --- | --- | --- |
| Transport | | | |
| Lodging | | | |
| Food & drink | | | |
| Activities | | | |
| Local transit & misc | | | |
| **Total** | | | |

## Packing & Pre-Trip Checklist
- [ ] Passports, IDs, printed/offline confirmations
- [ ] Medications and small first-aid kit
- [ ] Chargers, power adapters, battery pack
- [ ] Weather-appropriate clothing and footwear
- [ ] Notify bank / set card travel alerts and pause mail/deliveries

## Emergency Info
- **Local emergency number:** <Number>
- **Nearest embassy / consulate:** <Address & phone>
- **Travel insurance policy & hotline:** <Policy # & phone>
- **Lodging address & phone:** <Full address & phone>
- **Emergency contact at home:** <Name & phone>
"#;

/// Default filename for the document indexing template.
pub const DOCUMENT_INDEXING_TEMPLATE_NAME: &str = "DocumentIndexing.md";

/// Default Markdown content (with YAML front matter) for the document indexing template.
pub const DOCUMENT_INDEXING_TEMPLATE_CONTENT: &str = r#"---
title: "Document Indexing"
summary: "Structured index card for summarizing documents with provenance, abstract, tags, outline, entities, cross-references, and keywords."
tags:
  - template
  - indexing
  - knowledge-base
---

# Document Index: <Document Title>

## Metadata & Provenance
- **Source title:** <Original title>
- **Author(s) / Origin:** <Author, organization, or system>
- **Date created / published:** <YYYY-MM-DD>
- **Source location / URI:** <File path, URL, or archive ID>
- **Document type:** <Report / spec / article / meeting notes / contract / etc.>
- **Indexed date:** <YYYY-MM-DD>

## Abstract
- Provide a concise, neutral 2–5 sentence summary stating what the document covers and why it matters.

## Topics & Tags
- **Primary topics:** <Topic 1>, <Topic 2>
- **Tags:** `#tag-1` `#tag-2` `#tag-3`

## Structured Outline
1. **<Section 1 heading>** — <Brief summary of section content>
2. **<Section 2 heading>** — <Brief summary of section content>
3. **<Section 3 heading>** — <Brief summary of section content>

## Key Entities, Facts & Dates
| Type | Name / Value | Context / Significance |
| --- | --- | --- |
| Person / Org | | |
| Date / Deadline | | |
| Metric / Figure | | |
| Decision / Term | | |

## Action Items & Cross-References
- **Action items:**
  - [ ] <Owner — task — due date>
- **Related notes / documents:**
  - [[<Related Note 1>]] — <Relationship>
  - [[<Related Note 2>]] — <Relationship>

## Retrieval Keywords
- <Comma-separated synonyms, acronyms, product codes, project names, and phrases for future search>
"#;

/// Returns all built-in default templates as `(filename, content)` pairs.
pub fn default_templates() -> &'static [(&'static str, &'static str)] {
    &[
        (
            KNOWLEDGE_RESEARCH_TEMPLATE_NAME,
            KNOWLEDGE_RESEARCH_TEMPLATE_CONTENT,
        ),
        (
            PRODUCT_RESEARCH_TEMPLATE_NAME,
            PRODUCT_RESEARCH_TEMPLATE_CONTENT,
        ),
        (TRIP_PLANNING_TEMPLATE_NAME, TRIP_PLANNING_TEMPLATE_CONTENT),
        (
            DOCUMENT_INDEXING_TEMPLATE_NAME,
            DOCUMENT_INDEXING_TEMPLATE_CONTENT,
        ),
    ]
}

/// Ensures `templates_dir` exists, seeds the default templates only when creating
/// the directory for the first time, and ensures the `.keep` sentinel exists.
///
/// Leaving an existing directory's template files untouched preserves user edits
/// and deletions across restarts, matching `AppConfig::create_skills_dir`.
pub fn create_templates_dir(templates_dir: &Path) -> io::Result<()> {
    if templates_dir.exists() && !templates_dir.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            format!(
                "Templates path exists and is not a directory: {}",
                templates_dir.display()
            ),
        ));
    }

    if !templates_dir.exists() {
        std::fs::create_dir_all(templates_dir)?;
        for (filename, content) in default_templates() {
            std::fs::write(templates_dir.join(filename), content)?;
        }
    }

    seed_keep_file(templates_dir)?;
    Ok(())
}

/// Writes a `.keep` sentinel file into `dir` if it does not already exist.
fn seed_keep_file(dir: &Path) -> io::Result<()> {
    let keep = dir.join(KEEP_FILE_NAME);
    if !keep.exists() {
        std::fs::write(keep, "")?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Tests live in the sibling `templates_tests.rs` sidecar.
// ---------------------------------------------------------------------------

#[cfg(test)]
#[path = "templates_tests.rs"]
mod tests;
