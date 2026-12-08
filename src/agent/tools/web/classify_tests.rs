//! Unit tests for `tools/web/classify.rs` (port of `test_classify.py` and `test_false_walls.py`).

use super::*;

const CLEAN_PAGE: &str = "<!doctype html><html><head><title>Example Domain</title></head>\
<body><h1>Example Domain</h1><p>This domain is for use in illustrative examples.</p>\
</body></html>";

#[test]
fn test_clean_page_is_not_blocked() {
    let info = classify_str(Some(200), Some(CLEAN_PAGE), None);
    assert!(!info.blocked);
    assert_eq!(info.reason, None);
}

#[test]
fn test_vendor_signatures_are_blocked() {
    let cases = [
        (
            403,
            "<html><head><title>Just a moment...</title></head><body>wait</body></html>",
            "cloudflare_challenge",
        ),
        (
            200,
            r#"<script src="https://geo.captcha-delivery.com/captcha/"></script>"#,
            "datadome",
        ),
        (
            200,
            r#"<div class="g-recaptcha" data-sitekey="abc"></div>"#,
            "recaptcha",
        ),
        (
            200,
            r#"<div class="h-captcha" data-sitekey="abc"></div>"#,
            "hcaptcha",
        ),
        (
            200,
            r#"<div class="cf-turnstile" data-sitekey="abc"></div>"#,
            "turnstile",
        ),
        (
            403,
            "<html><body>Access Denied ... Reference #18.abcd1234</body></html>",
            "akamai",
        ),
    ];
    for (status, body, expected) in cases {
        let info = classify_str(Some(status), Some(body), None);
        assert!(info.blocked, "expected blocked for {expected}");
        assert_eq!(info.reason, Some(expected));
    }
}

#[test]
fn test_status_codes_without_signatures_are_blocked() {
    for (status, expected) in [(429, "rate_limited"), (403, "http_403"), (503, "http_503")] {
        let info = classify_str(
            Some(status),
            Some("<html><body>plain error page</body></html>"),
            None,
        );
        assert!(info.blocked);
        assert_eq!(info.reason, Some(expected));
    }
}

#[test]
fn test_404_clean_page_is_not_blocked() {
    let info = classify_str(
        Some(404),
        Some("<html><body><h1>Not Found</h1></body></html>"),
        None,
    );
    assert!(!info.blocked);
    assert_eq!(info.reason, None);
}

#[test]
fn test_vendor_name_in_prose_is_not_a_wall() {
    let body = format!(
        "<html><body><h1>Security vendors</h1>{}</body></html>",
        "<p>Imperva and DataDome publish research about bot traffic.</p>".repeat(40)
    );
    assert!(!classify_str(Some(200), Some(&body), None).blocked);
}

#[test]
fn test_captcha_widget_on_content_page_is_not_a_wall() {
    let body = format!(
        "<html><body><h1>Contact us</h1>{}<div class=\"g-recaptcha\"></div></body></html>",
        "<p>Our office hours and address are listed here.</p>".repeat(60)
    );
    assert!(!classify_str(Some(200), Some(&body), None).blocked);
}

#[test]
fn test_vendor_script_on_real_page_is_not_a_wall() {
    let body = format!(
        "<html><head><title>Shop</title><script src=\"https://captcha.px-cloud.net/PX123/captcha.js\"></script></head><body><h1>Deals</h1>{}</body></html>",
        "<p>Thousands of products with fast delivery.</p>".repeat(80)
    );
    assert!(!classify_str(Some(200), Some(&body), None).blocked);
}

#[test]
fn test_cloudflare_marker_on_content_rich_page_is_not_a_wall() {
    let body = format!(
        "<html><head><title>Newest Questions - Stack Overflow</title><script src=\"https://pixel.sitescout.com/datadome.js\"></script></head><body><h1>Newest Questions</h1>{}</body></html>",
        "<p>Question about python asyncio event loops and how to await them.</p>".repeat(120)
    );
    let mut headers = HashMap::new();
    headers.insert("server".to_string(), "cloudflare".to_string());
    assert!(!classify_str(Some(403), Some(&body), Some(&headers)).blocked);
}

#[test]
fn test_cloudflare_challenge_page_is_still_blocked() {
    let body = "<html><head><title>Just a moment...</title></head>\
        <body><div id=\"challenge-platform\">Enable JavaScript and cookies to continue</div></body></html>";
    let mut headers = HashMap::new();
    headers.insert("server".to_string(), "cloudflare".to_string());
    let info = classify_str(Some(403), Some(body), Some(&headers));
    assert!(info.blocked);
    assert_eq!(info.reason, Some("cloudflare_challenge"));
}

#[test]
fn test_content_rich_page_with_challenge_title_is_still_blocked() {
    let body = format!(
        "<html><head><title>Just a moment...</title></head><body>{}</body></html>",
        "<p>padding text that makes the document look substantial.</p>".repeat(200)
    );
    assert!(classify_str(Some(200), Some(&body), None).blocked);
}

#[test]
fn test_bot_detection_interstitial_is_blocked() {
    let body = "<html><head><title>Authenticating...</title></head><body>\
        Redirecting to login...<script>var u='/account/login?from=bot-detection-anonymous'</script>\
        </body></html>";
    let info = classify_str(Some(401), Some(body), None);
    assert!(info.blocked);
    assert_eq!(info.reason, Some("bot_detection"));
}

#[test]
fn test_cloudflare_header_with_tiny_body_is_blocked() {
    let mut headers = HashMap::new();
    headers.insert("Server".to_string(), "cloudflare".to_string());
    let info = classify_str(Some(200), Some("<html></html>"), Some(&headers));
    assert!(info.blocked);
    assert_eq!(info.reason, Some("cloudflare_challenge"));
}

#[test]
fn test_bytes_and_none_body() {
    assert!(!classify(Some(200), Some(CLEAN_PAGE.as_bytes()), None).blocked);
    assert!(!classify(Some(200), None, None).blocked);
}

#[test]
fn test_looks_like_js_shell() {
    let shell = "<html><body><div id='root'></div><script>document.getElementById('root').textContent = 'ready';</script></body></html>";
    assert!(looks_like_js_shell(Some(shell), None, None));

    let text = "This page has plenty of server-rendered content. ".repeat(12);
    let solid = format!("<html><body><article><p>{text}</p></article></body></html>");
    assert!(!looks_like_js_shell(Some(&solid), None, None));

    let nav =
        "Best Gaming Monitors Budget Gaming PS5 4k Gaming OLED Budget Office Curved ".repeat(12);
    let nuxt = format!(
        "<html><body><nav>{nav}</nav></body><script>window.__NUXT__={{large:1}};</script></html>"
    );
    assert!(nav.len() < JS_SHELL_VISIBLE_FLOOR);
    assert!(looks_like_js_shell(Some(&nuxt), Some(200), None));

    let big = format!(
        "<html><body><ul><li>{}</li></ul></body><script>x()</script></html>",
        "deal title price store comments ".repeat(200)
    );
    assert!(!looks_like_js_shell(Some(&big), Some(200), None));

    assert!(!looks_like_js_shell(
        Some(r#"{"error":"<script> in payload"}"#),
        Some(200),
        Some("application/json")
    ));
    assert!(!looks_like_js_shell(
        Some(r#"<?xml version="1.0"?><s/>"#),
        Some(200),
        Some("application/xml")
    ));
    assert!(!looks_like_js_shell(
        Some(""),
        Some(200),
        Some("application/json")
    ));
    assert!(looks_like_js_shell(
        Some("<html><body></body><script>x</script>"),
        Some(200),
        Some("text/html")
    ));
    assert!(looks_like_js_shell(None, None, None));
    assert!(looks_like_js_shell(Some(""), None, None));
    assert!(!looks_like_js_shell(
        Some("<html><body>error</body></html>"),
        Some(500),
        None
    ));
}

#[test]
fn test_aws_waf_identifier_on_normal_page_is_not_a_wall() {
    let page = format!(
        "<html><head><title>Cryptocurrency Prices | CoinMarketCap</title></head><body>\
        <script>window.awsWafCookieDomainList = [\".coinmarketcap.com\"]</script>{}</body></html>",
        "<p>market data</p>".repeat(900)
    );
    let info = classify_str(Some(200), Some(&page), None);
    assert!(!info.blocked, "false wall: {:?}", info.reason);
}

#[test]
fn test_real_aws_waf_challenge_still_blocks() {
    let page = "<html><head><title>ERROR</title></head><body>\
        <h1>ERROR: The request could not be satisfied</h1>\
        <p>Your request was blocked as it might pose a security threat to the website.\
        </p><p>##[error-blocked-by-waf]##</p></body></html>";
    let info = classify_str(Some(200), Some(page), None);
    assert!(info.blocked);
    assert_eq!(info.reason, Some("aws_waf"));
}

#[test]
fn test_imdb_shipping_aws_waf_sdk_and_cookie_are_not_walls() {
    let sdk_page = format!(
        "<html><head><title>IMDb: Ratings and Reviews</title>\
        <script>window.awsWafCookieDomainList = ['.imdb.com'];</script>\
        <script src=\"https://fb423e1ef94f.us-east-1.sdk.awswaf.com/fb423e1ef94f/c3382d439950/challenge.js\"></script></head><body>{}</body></html>",
        "<p>title metadata</p>".repeat(700)
    );
    assert!(!classify_str(Some(200), Some(&sdk_page), None).blocked);

    let cookie_page = format!(
        "<html><head><title>Some Page</title></head><body>\
        <script>document.cookie='aws-waf-token=6400f2dd-dd68:00!AQ;';</script>{}</body></html>",
        "<p>content</p>".repeat(900)
    );
    assert!(!classify_str(Some(200), Some(&cookie_page), None).blocked);
}

#[test]
fn test_reddit_human_check_and_challenge_title_rules() {
    let wall = "<html><head><title>Reddit - Prove your humanity</title></head>\
        <body><div>Verifying you are human. This may take a few seconds.</div></body></html>";
    let info = classify_str(Some(200), Some(wall), None);
    assert!(info.blocked);
    assert_eq!(info.reason, Some("challenge_page"));

    let article = format!(
        "<html><head><title>How to fix 'Prove your humanity' loops</title></head><body>{}</body></html>",
        "<p>Step by step: clear the site cookie, disable conflicting extensions, then reload the page and complete the checkbox challenge once.</p>".repeat(90)
    );
    assert!(!classify_str(Some(200), Some(&article), None).blocked);
}

#[test]
fn test_human_interstitial_and_docs_about_vendor() {
    let interstitial = "<!DOCTYPE html><html class=\"\"><head></head><body>\
        <script type=\"text/javascript\" src=\"/GylTi/G/4A/6tQE/N_CCDyps?v=3695b50e\"></script>\
        <div id=\"sec-if-cpt-container\" role=\"main\" style=\"display:none\"></div>\
        </body></html>";
    let info = classify_str(Some(200), Some(interstitial), None);
    assert!(info.blocked);
    assert_eq!(info.reason, Some("perimeterx"));

    let docs = format!(
        "<html><head><title>Debugging HUMAN verification interstitials</title></head><body>\
        <p>The interstitial renders into a div with id sec-if-cpt-container and stays hidden until the sensor posts a valid payload.</p>{}</body></html>",
        "<p>Check the sensor script, the cookie it sets, and the request body.</p>".repeat(90)
    );
    assert!(!classify_str(Some(200), Some(&docs), None).blocked);
}

#[test]
fn test_gtms_noscript_vs_real_enable_javascript() {
    let xda = format!(
        "<html><head><title>AI &amp; Machine Learning | XDA Forums</title></head><body>\
        <noscript><iframe src=\"https://www.googletagmanager.com/ns.html?id=GTM-WGHPZ8\" height=\"0\" width=\"0\" style=\"display:none;visibility:hidden\"></iframe></noscript>\
        {}<footer>You need to enable JavaScript to run this app.</footer></body></html>",
        "<p>AirColibri - local LLM generation on a consumer NVIDIA GPU. Latest: idkur Nov 18, 2026.</p>".repeat(40)
    );
    let info = classify_str(Some(200), Some(&xda), None);
    assert!(!info.blocked, "false wall: {:?}", info.reason);

    let real = "<html><head><title>App</title></head><body>\
        <noscript><p>Please enable JavaScript to continue.</p></noscript></body></html>";
    assert!(classify_str(Some(200), Some(real), None).blocked);
}

#[test]
fn test_normal_article_with_datadome_script_is_not_a_wall() {
    let page = format!(
        "<html><head><title>Forum category</title></head><body>\
        <script src=\"https://geo.captcha-delivery.com/captcha.js\"></script>{}</body></html>",
        "<p>Thread listing: local LLM generation on a consumer GPU, latest activity and reply counts for each discussion in the forum.</p>".repeat(45)
    );
    assert!(!classify_str(Some(200), Some(&page), None).blocked);
}

#[test]
fn test_three_thresholds_and_empty_render() {
    let short_complete = format!(
        "<html><head><title>Example Domain</title><script>document.location.href</script>\
        </head><body><div><h1>Example Domain</h1>{}<p>More information...</p></div></body></html>",
        "<p>This domain is for use in illustrative examples in documents. You may use this domain in literature without prior coordination or asking for permission.</p>".repeat(6)
    );
    assert!(visible_len(&short_complete) >= 800);
    assert!(!renders_empty(Some(&short_complete)));
    assert!(renders_empty(Some(
        "<html><head><title>Reddit</title></head><body><script>x</script></body></html>"
    )));
    assert!(JS_SHELL_VISIBLE_FLOOR > RENDERED_SHELL_MAX_VISIBLE);
    assert!(RENDERED_SHELL_MAX_VISIBLE > NOTHING_ARRIVED_VISIBLE);
}

#[test]
fn test_login_gate_and_content_richness_beyond_signature_window() {
    let instagram_like = format!(
        "<html><head><title>Log into Instagram</title></head><body>\
        <p>{}</p><input type=\"password\" name=\"password\"/></body></html>",
        "Log into Instagram. Mobile number, username or email. Password. Forgot password? "
            .repeat(11)
    );
    let v = visible_len(&instagram_like);
    assert!(
        (RENDERED_SHELL_MAX_VISIBLE..JS_SHELL_VISIBLE_FLOOR).contains(&v),
        "visible={v}"
    );
    let info = classify_str(Some(200), Some(&instagram_like), None);
    assert!(info.blocked);
    assert_eq!(info.reason, Some("login_gate"));

    let filler = format!("<script>var payload = '{}';</script>", "x".repeat(300_000));
    let rich_past_window = format!(
        "<html><head><title>Real Article</title></head><body>{filler}<div class=\"datadome-widget\"></div>{}</body></html>",
        "<p>genuine article text goes here.</p>".repeat(700)
    );
    assert!(rich_past_window.len() > 300_000);
    assert!(!classify_str(Some(200), Some(&rich_past_window), None).blocked);
}
