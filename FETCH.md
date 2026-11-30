> **GUARDRAIL**: This specification captures reverse-engineered URL retrieval requirements for `web_fetch`. Keep requirements synchronized with implemented behaviour and alert maintainers if any drift is discovered.

# Web Fetch URL Retrieval Specification

## Summary

This document specifies the functional, security, resilience, and caching requirements for FastMD's `web_fetch` URL retrieval pipeline. It defines a two-tier retrieval model — direct HTTP retrieval followed by conditional headless browser rendering — with strict Server-Side Request Forgery (SSRF) protection, content-aware anti-bot and login-gate classification, honest failure verdicts, HTML-to-Markdown conversion, and paginated caching.

## Scope

Covers URL validation and network safety, Tier 1 direct HTTP retrieval, Tier 2 headless browser rendering and passive challenge observation, response classification and refusal semantics, Markdown sanitization, and cursor-based pagination for `web_fetch`.

## Requirements

The requirements below have been formatted using the **Easy Approach to Requirements Syntax (EARS)**, utilizing Ubiquitous, Event-Driven (`When`), State-Driven (`While`), Unwanted Behavior (`If ... then`), and Optional Feature (`Where`) templates.

### 1. URL Normalization & Network Security

- **[FETCH-001]** The system SHALL accept only `http` and `https` target URLs containing a non-empty host, a valid non-zero port, and a trimmed length not exceeding 2,048 bytes.
- **[FETCH-002]** If an input URL is empty, malformed, exceeds 2,048 bytes, specifies any scheme other than `http` or `https`, or specifies port `0` or an out-of-range port, then the system SHALL reject the request prior to opening any network connection and report the corresponding refusal code (`invalid_url`, `invalid_scheme`, or `invalid_port`).
- **[FETCH-003]** If an input URL contains embedded user credentials (`username` or `password`), then the system SHALL reject the request prior to opening any network connection with `credentials_not_allowed`.
- **[FETCH-004]** When normalizing a valid URL, the system SHALL lowercase domain hostnames, strip trailing dots from hostnames, remove URL fragments (`#...`), and normalize an empty path to `/`.
- **[FETCH-005]** While private-network access is disabled, the system SHALL reject loopback, local, and cloud-metadata hostnames (`localhost`, `*.localhost`, `localhost.localdomain`, `*.internal`, `metadata`, `metadata.google.internal`, and `instance-data`) before connecting with `private_host`.
- **[FETCH-006]** While private-network access is disabled, if a literal IP address or any DNS-resolved IPv4 or IPv6 address (including IPv4-mapped IPv6 addresses) belongs to a non-public range — unspecified, loopback, RFC 1918 private, RFC 6598 shared/CGNAT (`100.64.0.0/10`), link-local, unique-local, multicast, documentation, NAT64, benchmarking, IETF protocol-assignment, 6to4 relay, or reserved space — then the system SHALL reject the request prior to connecting with `private_address`; if hostname resolution yields no usable addresses, then the system SHALL reject with `dns_failure`.
- **[FETCH-007]** While private-network access is disabled, when initiating a direct HTTP connection to a validated domain host, the system SHALL pin the connection to the public IP addresses verified during URL validation so DNS rebinding cannot redirect the transport to a non-public address.
- **[FETCH-008]** When an upstream server responds with an HTTP redirect (up to a maximum of 10 hops, rejecting chains exceeding 10 hops or missing a valid redirect target) or triggers a top-level browser document navigation redirect, the system SHALL re-validate every redirect target URL and its resolved addresses against the same URL and public-network rules before following it.
- **[FETCH-009]** Where private-network access is explicitly enabled in configuration (`web_fetch_allow_private_networks = true`; default `false`), the system SHALL permit connections to private, loopback, and internal network addresses while continuing to enforce URL length, syntax, scheme, port, and embedded-credential restrictions.

### 2. Two-Tier Retrieval, Time Budgeting & Quality Selection

- **[FETCH-010]** When retrieving a validated URL, the system SHALL attempt lightweight direct HTTP retrieval (Tier 1) first before considering headless browser rendering (Tier 2).
- **[FETCH-011]** The system SHALL enforce an overall per-request wall-clock timeout budget (45 seconds by default), granting Tier 1 a bounded share (45% of remaining budget, clamped to at least 8 seconds while reserving at least 15 seconds for Tier 2 whenever total remaining budget exceeds 23 seconds).
- **[FETCH-012]** When a compatible Chromium-based browser is available on the host, the system SHALL align the direct HTTP `User-Agent` request header with that browser's `User-Agent`, falling back to a standard desktop browser `User-Agent` otherwise.
- **[FETCH-013]** The system SHALL limit buffered HTTP and browser response payloads to 5 MB per retrieval attempt, truncating oversized streams cleanly without unbounded memory growth.
- **[FETCH-014]** When decoding direct HTTP textual payloads, the system SHALL honor a recognized character encoding declared in the `Content-Type` header and fall back to lossy UTF-8 decoding otherwise.
- **[FETCH-015]** When direct HTTP retrieval returns a textual `2xx` or `3xx` response that is not classified as blocked and does not appear to be a thin JavaScript shell, the system SHALL accept the Tier 1 document immediately without launching a browser.
- **[FETCH-016]** If direct HTTP retrieval fails with a transport or timeout error, returns a `4xx` status code, is classified as blocked, or returns HTML resembling a thin JavaScript shell (containing `<script` with fewer than 1,500 visible characters in the body), then — where a compatible local browser is available and request budget remains — the system SHALL escalate to headless browser rendering.
- **[FETCH-017]** Where no compatible local browser is available, or if headless browser rendering fails with a launch or transport error after direct HTTP already obtained a response, the system SHALL evaluate and return the Tier 1 verdict rather than failing solely because browser rendering was unavailable.
- **[FETCH-018]** When both direct HTTP retrieval and headless browser rendering produce candidate documents, the system SHALL score each candidate by usability (not blocked, HTTP status below `400`, and at least 150 visible characters) and visible text length, retaining the direct HTTP document whenever it was usable, non-empty (at least 800 visible characters), and scored higher than the browser-rendered result.

### 3. Headless Browser Rendering, Challenge Handling & Isolation

- **[FETCH-019]** The system SHALL execute browser-backed fetches headlessly without displaying visible windows or stealing desktop focus, using an isolated ephemeral session that neither reads nor mutates the user's personal browser profile, saved credentials, or browsing history.
- **[FETCH-020]** While rendering a page in the headless browser, if an active anti-bot interstitial or JavaScript verification challenge (`cloudflare_challenge`, `datadome`, `perimeterx`, `akamai`, `imperva`, `aws_waf`, or `js_required`) is detected, then the system SHALL poll passively for automatic clearance (up to 20 seconds within remaining request budget) and SHALL NOT click challenge widgets, solve CAPTCHAs, or automate human-verification gates.
- **[FETCH-021]** While passively observing a challenge page whose visible text and HTML remain unchanged across consecutive polls beyond the stability threshold (8 seconds by default, shortened to 1.5 seconds for 15 minutes after an origin produces 2 consecutive static walls), the system SHALL terminate waiting early and report the block verdict.
- **[FETCH-022]** When a browser-rendered `2xx` HTML document is unblocked yet initially contains fewer than 1,500 visible characters, the system SHALL poll DOM settlement (up to 8 seconds within remaining budget) until visible text reaches at least 1,500 characters and stabilizes for 1.2 seconds, or until the settle budget expires.
- **[FETCH-023]** When the serialized outer HTML of a browser-rendered page still resembles a thin JavaScript shell, the system SHALL flatten open Shadow DOM subtrees into the HTML snapshot and adopt the flattened markup if it increases visible text above both the unflattened snapshot and the 1,500-character floor.
- **[FETCH-024]** While in-memory browser session state is active within the running process, the system SHALL retain per-origin earned cookies strictly in memory (bounded to 64 origins via LRU eviction with a 15-minute TTL, never written to disk) and restore unexpired cookies before subsequent browser navigations to the same origin.
- **[FETCH-025]** When passive challenge observation detects a newly earned clearance cookie while the interstitial remains displayed and at least 4 seconds of request budget remain, the system SHALL reload the target URL once to retrieve the cleared page.
- **[FETCH-026]** The system SHALL isolate each browser fetch in its own ephemeral tab that is closed upon completion, and recycle an idle shared headless browser process after 50 completed fetches.

### 4. Content Classification & Honest Refusal Contract

- **[FETCH-027]** The system SHALL classify retrieved responses for hard blocks (`cloudflare_block`, HTTP `429` `rate_limited`), soft anti-bot/WAF/CAPTCHA walls (`cloudflare_challenge`, `akamai`, `imperva`, `aws_waf`, `bot_detection`, `captcha_generic`, `js_required`, `datadome`, `perimeterx`, `recaptcha`, `hcaptcha`, `turnstile`, and `challenge_page`), authentication walls (`login_gate`), and low-content `403`/`503` blocks (`http_403` and `http_503`), while exempting content-rich pages (at least 1,500 visible characters without a challenge title) from false-positive soft-signature matches.
- **[FETCH-028]** If the final evaluated response is classified as blocked, then the system SHALL fail the fetch with an explicit `blocked: <reason>` error (including the HTTP status code when known) rather than returning challenge or login HTML as page content.
- **[FETCH-029]** If an upstream response reports a non-textual binary `Content-Type` (outside `text/*`, `application/xhtml+xml`, `application/json`, `application/xml`, JavaScript media types, or `+json`/`+xml` structured suffixes), then the system SHALL reject the response with `unsupported_content_type: <media-type>`.
- **[FETCH-030]** If the final unblocked response carries an HTTP `4xx` or `5xx` status code, then the system SHALL fail the fetch with `http_error: upstream returned HTTP <status>`.
- **[FETCH-031]** If the final unblocked HTML document contains fewer than 800 visible characters after rendering (or remains an unrendered JavaScript shell when no browser is available), then the system SHALL fail the fetch with `rendered_shell` rather than returning empty boilerplate.
- **[FETCH-032]** If a fetch results in any refusal or error verdict, then the system SHALL NOT store the failed payload in the web document cache.
- **[FETCH-033]** The system SHALL emit structured diagnostic log events carrying standardized error codes (`WEB-4002` through `WEB-4007`, and `TOOL-W001`) for URL/SSRF rejections, upstream blocks, HTTP error statuses, empty rendered shells, unsupported non-textual media types, and transport or browser failures.

### 5. Markdown Conversion, Caching & Cursor Pagination

- **[FETCH-034]** When an HTML document is accepted, the system SHALL convert it to Markdown and replace inline `data:` image URIs with `[Image: <alt-or-title>]` or `[Image]` placeholders while preserving external image links and hyperlinks (`TOOL-048`).
- **[FETCH-035]** When a non-HTML textual payload (such as plain text, JSON, or XML) is accepted, the system SHALL preserve the decoded textual body verbatim without HTML-to-Markdown conversion.
- **[FETCH-036]** The system SHALL cache accepted converted documents and their lowercased HTTP response headers in memory keyed by canonicalized URL for 30 minutes (`TOOL-008`, `TOOL-030`).
- **[FETCH-037]** When `web_fetch` is invoked with a `url`, no `cursor`, and `force_refetch` disabled (default), if a live cache entry exists for the normalized URL, then the system SHALL serve the cached document (`from_cache = true`) without making network requests or launching a browser.
- **[FETCH-038]** Where `force_refetch` is enabled (`true`), the system SHALL invalidate any existing cache entry for the normalized URL and execute a fresh fetch before caching the verified result (`TOOL-009`).
- **[FETCH-039]** Where response headers are requested (`headers = true`) on an initial `web_fetch` call, the system SHALL include the lowercased HTTP response headers map in the response (`TOOL-005`).
- **[FETCH-040]** The system SHALL paginate `web_fetch` content in fixed 64-line slices using opaque `cursor` tokens, returning `content`, `count`, `total_lines`, a continuation `cursor` while lines remain, and `hint = "Final page."` when exhausted (`TOOL-006`, `TOOL-007`, `TOOL-025`, `TOOL-026b`, `TOOL-029`, `TOOL-031`), and if neither `url` nor `cursor` is provided, then the system SHALL return an actionable input error.

### 6. Continuous-Improvement Diagnostic Telemetry

- **[FETCH-041]** For every `web_fetch` URL or cache-hit invocation, the system SHALL emit a non-blocking structured diagnostic telemetry event (`tool.web_fetch.outcome`) recording the sanitized requested and final URLs, target host, high-level outcome, deciding tier, HTTP status, content type, sanitized page title, byte and visible-character counts, elapsed latency, Tier 1 and Tier 2 escalation triggers and timings, and headless browser challenge, settlement, Shadow DOM flattening, and cookie counts (`NFR-002`, `NFR-008`).
- **[FETCH-042]** Before emitting URL or browser diagnostic telemetry to any log sink, the system SHALL redact embedded URL credentials, strip URL fragments, mask sensitive query parameter values, and omit raw cookie values so authentication secrets and personally identifiable tokens cannot leave the application boundary (`NFR-009`).

---

## Cross-References & Verification Matrix

| Area | Related Upstream Specs | Verification Coverage |
|---|---|---|
| URL validation & SSRF | Config `web_fetch_allow_private_networks` | 15-target SSRF security probe (`security_probe_15_targets_all_refused`) + DNS-pinning unit tests |
| Anti-bot & shell classification | Honest error verdicts | Classifier unit suite covering vendor walls, login gates, and false-wall exemptions |
| Two-tier budget & quality ranking | HTTP-first + CDP escalation | Clock-split, `doc_quality` regression prevention, and tier fallback unit tests |
| Ephemeral browser & cookie state | Headless isolation | In-memory cookie TTL/LRU, static-wall memory, and 21-target live web matrix (`live_web_fetch_matrix_21_targets`) |
| Markdown, cache & cursor paging | `TOOL-005`..`TOOL-010`, `TOOL-026b`, `TOOL-048` | Data URI sanitization, cache bypass/reuse, and 64-line pagination unit tests |
