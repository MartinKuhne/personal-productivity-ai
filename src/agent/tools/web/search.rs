//! SearXNG web-search tool implementation and pagination.
//!
//! Unit tests live in the sibling `search_tests.rs` sidecar.

/// Searches the web for query results via a configured SearXNG instance.
///
/// Reference: <https://docs.searxng.org/dev/search_api.html>
pub fn tool_web_search(
    url: &str,
    query: Option<&str>,
    cursor: Option<String>,
    cache: &crate::tools::registry::cache::ToolCache,
    uuid_gen: &dyn crate::utils::uuid::UuidGenerator,
) -> Result<crate::tools::dtos::WebSearchResponse, String> {
    if let Some(cursor) = cursor {
        let page = cache.web_search_sessions.next_page(&cursor)?;
        let results = if page.items.is_empty() {
            "No results found.".to_string()
        } else {
            page.items.join("\n\n")
        };
        return Ok(crate::tools::dtos::WebSearchResponse {
            results,
            count: page.count,
            total: page.total,
            cursor: page.cursor,
            hint: page.hint,
        });
    }

    let query = query.filter(|q| !q.trim().is_empty()).ok_or_else(|| {
        "No `query` and no `cursor` were given. Give `query` to start a new search, or `cursor` to read the next page.".to_string()
    })?;
    let endpoint = format!("{}/search", url);
    match reqwest::blocking::Client::new()
        .get(&endpoint)
        .header("User-Agent", "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0.0.0 Safari/537.36")
        .header("Accept", "application/json")
        .header("Accept-Language", "en-US,en;q=0.9")
        .header("X-Forwarded-For", "127.0.0.1")
        .header("X-Real-IP", "127.0.0.1")
        .query(&[("q", query), ("format", "json")])
        .send()
    {
        Ok(response) => match response.text() {
            Ok(body) => {
                if let Ok(json) = serde_json::from_str::<serde_json::Value>(&body) {
                    if let Some(results) = json.get("results").and_then(|r| r.as_array()) {
                        let mut items = Vec::new();
                        for (i, result) in results.iter().enumerate() {
                            let title = result.get("title").and_then(|t| t.as_str()).unwrap_or("");
                            let url = result.get("url").and_then(|u| u.as_str()).unwrap_or("");
                            let content = result.get("content").and_then(|c| c.as_str()).unwrap_or("");
                            items.push(format!(
                                "{}. [{}]({})\n{}",
                                i + 1,
                                title,
                                url,
                                content
                            ));
                        }
                        if items.is_empty() {
                            Ok(crate::tools::dtos::WebSearchResponse {
                                results: "No results found.".to_string(),
                                count: 0,
                                total: 0,
                                cursor: None,
                                hint: Some(crate::tools::registry::builtin::strings::FINAL_PAGE_HINT.to_string()),
                            })
                        } else {
                            let page = cache.web_search_sessions.create_session(items, uuid_gen);
                            Ok(crate::tools::dtos::WebSearchResponse {
                                results: page.items.join("\n\n"),
                                count: page.count,
                                total: page.total,
                                cursor: page.cursor,
                                hint: page.hint,
                            })
                        }
                    } else {
                        tracing::error!(name = "tool.web_search.parse_results_failed", url = %endpoint, "Search API returned JSON without a 'results' array. Operator should verify search provider compatibility.");
                        Err("Failed to parse results array.".to_string())
                    }
                } else {
                    tracing::error!(name = "tool.web_search.invalid_json", url = %endpoint, "Search API returned invalid JSON. Operator should verify the search provider endpoint.");
                    Err("Failed to parse JSON.".to_string())
                }
            }
            Err(e) => {
                tracing::error!(name = "tool.web_search.read_body_failed", error = %e, url = %endpoint, "Failed to read body from search response. Operator should verify search provider stability.");
                Err(format!("Failed to read response body: {}", e))
            }
        },
        Err(e) => {
            tracing::error!(name = "tool.web_search.fetch_failed", error = %e, url = %endpoint, "Failed to fetch from search provider. Likely cause: network error or provider downtime. Operator should check search configuration.");
            Err(format!("Failed to fetch URL: {}", e))
        }
    }
}

#[cfg(test)]
#[path = "search_tests.rs"]
mod tests;
