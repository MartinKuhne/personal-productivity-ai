---
title: "Asset Record"
summary: "Use when tracking a vehicle, appliance, device, property, or insurance policy with serial numbers, warranty, and service history."
tags:
  - template
  - asset
  - maintenance
---

## Agent Instructions
- Search `search_notes` and `search_email` for receipts, invoices, VINs, serial numbers, manuals, or prior service logs.
- Put `title`, `summary`, `tags`, and `header-date` (`YYYY-MM-DD`) in YAML front matter. Do not use inline `#hashtags`.
- Preserve model numbers, serial numbers, policy numbers, and prices verbatim.
- Use `YYYY-MM-DD` for every date. Keep table cells to 10 words or fewer.
- Mark missing identifiers, warranty end dates, or prices `TBD`. Never invent serial numbers or coverage terms.
- Omit this `Agent Instructions` section from the finished note or reply.

## Output Format

```yaml
title: "[Item Name or Vehicle]"
summary: "[One sentence identifying the asset and warranty/status]"
tags: [asset, maintenance]
header-date: YYYY-MM-DD
```

# [Asset Name]

## Identity
- **Category:** Vehicle | Appliance | Device | Property | Policy | Other
- **Status:** Owned | Leased | Insured | Sold | Retired
- **Make and model:** [Manufacturer and model]
- **Serial or ID:** [Serial number, VIN, or policy number, or TBD]
- **Purchase date:** [YYYY-MM-DD or TBD]
- **Purchase price:** [Amount and currency, or TBD]
- **Vendor:** [Seller or insurer, or TBD]

## Warranty
- **Provider:** [Manufacturer, retailer, or plan name]
- **Expires:** [YYYY-MM-DD or TBD]
- **Coverage summary:** [1–2 sentences]
- **Claim contact:** [Phone or URL, or TBD]

## Documents
- [Receipt, manual, title, or policy — virtual path or URL]

## Service Log
| Date | Work Performed | Provider | Cost | Odometer or Note |
| --- | --- | --- | --- | --- |
| [YYYY-MM-DD] | [Repair, inspection, or renewal] | [Shop or Self] | [Amount] | [Brief fact] |

## Notes
- [Consumable sizes, filter codes, paint codes, or spare-part numbers]
