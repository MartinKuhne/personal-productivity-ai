//! Unit tests for `tools/web/data_uri.rs`.

use super::*;

/// `replace_inline_image_data_uris` rewrites inline `data:` images to an
/// `[Image: …]` placeholder while leaving every other link construct untouched.
#[test]
fn test_replace_inline_image_data_uris_pure_unit_tests() {
    let cases: Vec<(&str, &str, &str)> = vec![
        (
            "basic with alt text",
            "![Logo](data:image/png;base64,AAAA)",
            "[Image: Logo]",
        ),
        (
            "empty alt text",
            "![](data:image/png;base64,AAAA)",
            "[Image]",
        ),
        (
            "whitespace-only alt text",
            "![   ](data:image/png;base64,AAAA)",
            "[Image]",
        ),
        (
            "title fallback when alt text is empty",
            r#"![](data:image/png;base64,AAAA "Company Diagram")"#,
            "[Image: Company Diagram]",
        ),
        (
            "alt text prioritized over title",
            r#"![Chart](data:image/png;base64,AAAA "Company Diagram")"#,
            "[Image: Chart]",
        ),
        (
            "angle bracket wrapped URI",
            "![SVG](<data:image/svg+xml;utf8,<svg></svg>> )",
            "[Image: SVG]",
        ),
        (
            "regular web image preserved",
            "![Photo](https://example.com/pic.png)",
            "![Photo](https://example.com/pic.png)",
        ),
        (
            "relative image preserved",
            "![Logo](/assets/logo.png)",
            "![Logo](/assets/logo.png)",
        ),
        (
            "regular hyperlink with data URI preserved",
            "[Download](data:application/pdf;base64,AAAA)",
            "[Download](data:application/pdf;base64,AAAA)",
        ),
        (
            "image nested inside a link",
            "[![Thumb](data:image/png;base64,AAAA)](https://example.com)",
            "[[Image: Thumb]](https://example.com)",
        ),
        (
            "multiple images mixed with text",
            "Intro ![A](data:image/png;base64,111) middle ![Remote](https://example.com/b.jpg) end ![](data:image/jpeg;base64,222).",
            "Intro [Image: A] middle ![Remote](https://example.com/b.jpg) end [Image].",
        ),
        ("empty input", "", ""),
        ("plain text", "Hello World", "Hello World"),
        ("unclosed alt text", "![unclosed alt", "![unclosed alt"),
        ("alt without url", "![alt]", "![alt]"),
        ("unclosed url", "![alt](unclosed url", "![alt](unclosed url"),
    ];
    for (label, input, expected) in cases {
        assert_eq!(
            replace_inline_image_data_uris(input),
            expected,
            "case '{label}': input {input:?}"
        );
    }
}
