use std::net::IpAddr;
use std::path::PathBuf;
use std::time::Duration;

use reqwest::Url;
use serde::{Deserialize, Serialize};
use tokio::process::Command;
use tracing::{info, warn};

use crate::config::WebConfig;
use crate::error::{PezoError, Result};

const MAX_RESPONSE_BYTES: usize = 2 * 1024 * 1024; // 2 MiB hard cap
const DEFAULT_MAX_MARKDOWN_CHARS: usize = 16_000;

/// Backend that satisfied a web fetch request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WebFetchBackend {
    Obscura,
    HttpMarkdown,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WebLink {
    pub text: String,
    pub href: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WebFetchRequest {
    pub url: String,
    #[serde(default)]
    pub render_js: bool,
    #[serde(default)]
    pub max_chars: Option<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WebFetchResult {
    pub url: String,
    pub final_url: String,
    pub title: Option<String>,
    pub markdown: String,
    pub links: Vec<WebLink>,
    pub backend: WebFetchBackend,
    pub status_code: Option<u16>,
    pub truncated: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WebFetcherStatus {
    pub obscura_available: bool,
    pub obscura_bin: Option<String>,
    pub http_markdown_enabled: bool,
    pub ssrf_protection: bool,
}

/// Lightweight web reader supporting **Obscura** (headless Rust browser when installed)
/// and a zero-bloat native Rust HTTP -> HTML-to-Markdown converter with SSRF protection.
#[derive(Clone)]
pub struct WebFetcher {
    http: reqwest::Client,
    obscura_bin: Option<PathBuf>,
    timeout: Duration,
    allow_private_ips: bool,
}

impl WebFetcher {
    pub fn from_config(cfg: &WebConfig) -> Result<Self> {
        let timeout = Duration::from_secs(cfg.timeout_secs.clamp(5, 60));
        let http = reqwest::Client::builder()
            .timeout(timeout)
            .redirect(reqwest::redirect::Policy::limited(5))
            .user_agent(concat!(
                "Mozilla/5.0 (compatible; PezoBot/",
                env!("CARGO_PKG_VERSION"),
                "; +https://github.com/mngx808/pezo)"
            ))
            .build()?;

        let obscura_bin = cfg
            .obscura_bin
            .as_deref()
            .map(PathBuf::from)
            .filter(|p| p.is_file())
            .or_else(find_obscura_binary);

        Ok(Self {
            http,
            obscura_bin,
            timeout,
            allow_private_ips: false,
        })
    }

    pub fn status(&self) -> WebFetcherStatus {
        WebFetcherStatus {
            obscura_available: self.obscura_bin.is_some(),
            obscura_bin: self
                .obscura_bin
                .as_ref()
                .map(|p| p.display().to_string()),
            http_markdown_enabled: true,
            ssrf_protection: !self.allow_private_ips,
        }
    }

    /// Fetches a URL using Obscura (when `render_js` is true and Obscura is installed)
    /// or the lightweight native HTTP -> Markdown fetcher.
    pub async fn fetch(&self, req: &WebFetchRequest) -> Result<WebFetchResult> {
        let parsed = self.validate_url(&req.url)?;
        let max_chars = req
            .max_chars
            .unwrap_or(DEFAULT_MAX_MARKDOWN_CHARS)
            .clamp(256, 100_000);

        if req.render_js {
            if let Some(ref bin) = self.obscura_bin {
                match self.fetch_via_obscura(bin, parsed.as_str(), max_chars).await {
                    Ok(res) => return Ok(res),
                    Err(err) => {
                        warn!(
                            url = %parsed,
                            error = %err,
                            "Obscura fetch failed; falling back to native HTML-to-Markdown fetcher"
                        );
                    }
                }
            }
        }

        self.fetch_http_markdown(&parsed, max_chars).await
    }

    fn validate_url(&self, raw: &str) -> Result<Url> {
        let url = Url::parse(raw.trim())
            .map_err(|e| PezoError::Tool(format!("invalid URL '{raw}': {e}")))?;

        if url.scheme() != "http" && url.scheme() != "https" {
            return Err(PezoError::Tool(format!(
                "unsupported URL scheme '{}' (only http and https allowed)",
                url.scheme()
            )));
        }

        if !self.allow_private_ips {
            let host = url
                .host_str()
                .ok_or_else(|| PezoError::Tool("URL is missing a hostname".into()))?;
            let host_lower = host.to_lowercase();
            if host_lower == "localhost"
                || host_lower.ends_with(".localhost")
                || host_lower.ends_with(".local")
                || host_lower == "metadata.google.internal"
            {
                return Err(PezoError::SafetyRejected(format!(
                    "SSRF protection blocked private/local host '{host}'"
                )));
            }
            if let Ok(ip) = host.trim_matches(['[', ']']).parse::<IpAddr>() {
                if is_private_ip(ip) {
                    return Err(PezoError::SafetyRejected(format!(
                        "SSRF protection blocked private/loopback IP '{ip}'"
                    )));
                }
            }
        }

        Ok(url)
    }

    async fn fetch_via_obscura(
        &self,
        bin: &PathBuf,
        url: &str,
        max_chars: usize,
    ) -> Result<WebFetchResult> {
        let output = tokio::time::timeout(
            self.timeout,
            Command::new(bin)
                .arg("fetch")
                .arg("--html")
                .arg(url)
                .output(),
        )
        .await
        .map_err(|_| PezoError::Tool("Obscura timed out".into()))?
        .map_err(|e| PezoError::Tool(format!("failed to spawn Obscura: {e}")))?;

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            return Err(PezoError::Tool(format!(
                "Obscura exited with {}: {}",
                output.status,
                stderr.chars().take(200).collect::<String>()
            )));
        }

        let raw_html = String::from_utf8_lossy(&output.stdout).to_string();
        let (title, md, links) = html_to_markdown(&raw_html);
        let (markdown, truncated) = truncate_chars(&md, max_chars);

        info!(url, backend = "obscura", chars = markdown.len(), "Fetched page via Obscura");
        Ok(WebFetchResult {
            url: url.to_string(),
            final_url: url.to_string(),
            title,
            markdown,
            links,
            backend: WebFetchBackend::Obscura,
            status_code: Some(200),
            truncated,
        })
    }

    async fn fetch_http_markdown(&self, url: &Url, max_chars: usize) -> Result<WebFetchResult> {
        let resp = self
            .http
            .get(url.clone())
            .header(
                "Accept",
                "text/html,application/xhtml+xml,text/markdown,text/plain;q=0.9,*/*;q=0.5",
            )
            .send()
            .await
            .map_err(|e| PezoError::Tool(format!("web fetch error for '{url}': {e}")))?;

        let status_code = resp.status().as_u16();
        let final_url = resp.url().to_string();
        let content_type = resp
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("text/html")
            .to_lowercase();

        if !resp.status().is_success() {
            return Err(PezoError::Tool(format!(
                "web fetch for '{url}' returned HTTP {status_code}"
            )));
        }

        let bytes = resp
            .bytes()
            .await
            .map_err(|e| PezoError::Tool(format!("failed reading body for '{url}': {e}")))?;
        let slice = if bytes.len() > MAX_RESPONSE_BYTES {
            &bytes[..MAX_RESPONSE_BYTES]
        } else {
            &bytes[..]
        };
        let raw_text = String::from_utf8_lossy(slice).to_string();

        let (title, raw_md, links) = if content_type.contains("html") || content_type.contains("xml")
        {
            html_to_markdown(&raw_text)
        } else {
            (None, raw_text, Vec::new())
        };

        let (markdown, truncated) = truncate_chars(&raw_md, max_chars);
        Ok(WebFetchResult {
            url: url.to_string(),
            final_url,
            title,
            markdown,
            links,
            backend: WebFetchBackend::HttpMarkdown,
            status_code: Some(status_code),
            truncated,
        })
    }
}

/// Lightweight, pure-Rust HTML-to-Markdown converter preserving Arabic & English UTF-8 text.
pub fn html_to_markdown(html: &str) -> (Option<String>, String, Vec<WebLink>) {
    let title = extract_title(html);
    let cleaned = strip_ignored_blocks(html);

    let mut out = String::with_capacity(cleaned.len() / 2);
    let mut links: Vec<WebLink> = Vec::new();
    let mut seen_hrefs = std::collections::HashSet::new();

    let bytes = cleaned.as_bytes();
    let mut i = 0usize;
    let mut in_pre = false;
    let mut active_link_href: Option<String> = None;
    let mut active_link_text = String::new();

    while i < bytes.len() {
        if bytes[i] == b'<' {
            if let Some(rel_end) = cleaned[i..].find('>') {
                let raw_tag = &cleaned[i + 1..i + rel_end];
                let tag_trimmed = raw_tag.trim();
                let is_closing = tag_trimmed.starts_with('/');
                let name = tag_trimmed
                    .trim_start_matches('/')
                    .split(|c: char| c.is_whitespace() || c == '/')
                    .next()
                    .unwrap_or("")
                    .to_lowercase();

                match (is_closing, name.as_str()) {
                    (false, "h1") => push_block(&mut out, "# "),
                    (false, "h2") => push_block(&mut out, "## "),
                    (false, "h3") => push_block(&mut out, "### "),
                    (false, "h4") => push_block(&mut out, "#### "),
                    (false, "h5") => push_block(&mut out, "##### "),
                    (false, "h6") => push_block(&mut out, "###### "),
                    (true, "h1" | "h2" | "h3" | "h4" | "h5" | "h6") => out.push_str("\n\n"),
                    (false, "p" | "section" | "article" | "main" | "tr") => {
                        push_newline_if_needed(&mut out, 2);
                    }
                    (true, "p" | "div" | "section" | "article" | "tr") => {
                        push_newline_if_needed(&mut out, 1);
                    }
                    (false, "br") => out.push('\n'),
                    (false, "hr") => push_block(&mut out, "---\n"),
                    (false, "li") => {
                        push_newline_if_needed(&mut out, 1);
                        out.push_str("- ");
                    }
                    (true, "li") => push_newline_if_needed(&mut out, 1),
                    (false, "blockquote") => push_block(&mut out, "> "),
                    (true, "blockquote") => out.push_str("\n\n"),
                    (false, "pre") => {
                        in_pre = true;
                        push_block(&mut out, "```\n");
                    }
                    (true, "pre") => {
                        in_pre = false;
                        out.push_str("\n```\n\n");
                    }
                    (false, "code") if !in_pre => out.push('`'),
                    (true, "code") if !in_pre => out.push('`'),
                    (false, "strong" | "b") => out.push_str("**"),
                    (true, "strong" | "b") => out.push_str("**"),
                    (false, "em" | "i") => out.push('*'),
                    (true, "em" | "i") => out.push('*'),
                    (false, "a") => {
                        if let Some(href) = extract_attr(raw_tag, "href") {
                            if !href.starts_with("javascript:") && !href.starts_with('#') {
                                active_link_href = Some(href);
                                active_link_text.clear();
                            }
                        }
                    }
                    (true, "a") => {
                        if let Some(href) = active_link_href.take() {
                            let label = active_link_text.trim().to_string();
                            if !label.is_empty() {
                                out.push('[');
                                out.push_str(&label);
                                out.push_str("](");
                                out.push_str(&href);
                                out.push(')');
                                if links.len() < 50 && seen_hrefs.insert(href.clone()) {
                                    links.push(WebLink { text: label, href });
                                }
                            }
                            active_link_text.clear();
                        }
                    }
                    _ => {}
                }

                i += rel_end + 1;
                continue;
            }
        }

        // Plain text segment until next '<'
        let next_lt = cleaned[i..].find('<').map(|off| i + off).unwrap_or(bytes.len());
        let text_raw = &cleaned[i..next_lt];
        let decoded = decode_html_entities(text_raw);

        if active_link_href.is_some() {
            active_link_text.push_str(&collapse_inline_ws(&decoded));
        } else if in_pre {
            out.push_str(&decoded);
        } else {
            let norm = collapse_inline_ws(&decoded);
            if !norm.is_empty() {
                if !out.is_empty()
                    && !out.ends_with(['\n', ' ', '`', '*', '>', '-', '['])
                    && !norm.starts_with([',', '.', ';', ':', '!', '?', ')', ']'])
                {
                    out.push(' ');
                }
                out.push_str(&norm);
            }
        }

        i = next_lt;
    }

    let markdown = normalize_markdown_whitespace(&out);
    (title, markdown, links)
}

fn extract_title(html: &str) -> Option<String> {
    let lower = html.to_lowercase();
    let start = lower.find("<title")?;
    let after_open = html[start..].find('>')? + start + 1;
    let end = lower[after_open..].find("</title>")? + after_open;
    let title = collapse_inline_ws(&decode_html_entities(&html[after_open..end]));
    if title.is_empty() {
        None
    } else {
        Some(title)
    }
}

fn strip_ignored_blocks(html: &str) -> String {
    let mut s = strip_comments(html);
    for tag in ["script", "style", "noscript", "svg", "template", "head"] {
        s = strip_tag_block(&s, tag);
    }
    s
}

fn strip_comments(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(start) = rest.find("<!--") {
        out.push_str(&rest[..start]);
        if let Some(end) = rest[start + 4..].find("-->") {
            rest = &rest[start + 4 + end + 3..];
        } else {
            rest = "";
            break;
        }
    }
    out.push_str(rest);
    out
}

fn strip_tag_block(input: &str, tag: &str) -> String {
    let open_pat = format!("<{tag}");
    let close_pat = format!("</{tag}>");
    let mut out = String::with_capacity(input.len());
    let mut idx = 0usize;
    let lower = input.to_lowercase();

    while idx < input.len() {
        if let Some(rel) = lower[idx..].find(&open_pat) {
            let start = idx + rel;
            // Ensure tag boundary (space, '>', or '/')
            let after_name = start + open_pat.len();
            let valid_boundary = input
                .as_bytes()
                .get(after_name)
                .map(|b| b.is_ascii_whitespace() || *b == b'>' || *b == b'/')
                .unwrap_or(false);
            if !valid_boundary {
                out.push_str(&input[idx..after_name]);
                idx = after_name;
                continue;
            }
            out.push_str(&input[idx..start]);
            if let Some(close_rel) = lower[after_name..].find(&close_pat) {
                idx = after_name + close_rel + close_pat.len();
            } else {
                break;
            }
        } else {
            out.push_str(&input[idx..]);
            break;
        }
    }
    out
}

fn extract_attr(raw_tag: &str, attr: &str) -> Option<String> {
    let lower = raw_tag.to_lowercase();
    let needle = format!("{attr}=");
    let pos = lower.find(&needle)?;
    let rest = raw_tag[pos + needle.len()..].trim_start();
    if let Some(stripped) = rest.strip_prefix('"') {
        let end = stripped.find('"')?;
        Some(decode_html_entities(&stripped[..end]))
    } else if let Some(stripped) = rest.strip_prefix('\'') {
        let end = stripped.find('\'')?;
        Some(decode_html_entities(&stripped[..end]))
    } else {
        let end = rest
            .find(|c: char| c.is_whitespace() || c == '>')
            .unwrap_or(rest.len());
        Some(decode_html_entities(&rest[..end]))
    }
}

fn decode_html_entities(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.char_indices().peekable();
    while let Some((idx, ch)) = chars.next() {
        if ch == '&' {
            if let Some(semi_rel) = s[idx..].find(';') {
                if semi_rel <= 12 {
                    let entity = &s[idx + 1..idx + semi_rel];
                    let decoded = match entity {
                        "amp" => Some("&".to_string()),
                        "lt" => Some("<".to_string()),
                        "gt" => Some(">".to_string()),
                        "quot" => Some("\"".to_string()),
                        "apos" | "#39" => Some("'".to_string()),
                        "nbsp" => Some(" ".to_string()),
                        "mdash" => Some("—".to_string()),
                        "ndash" => Some("–".to_string()),
                        "hellip" => Some("…".to_string()),
                        e if e.starts_with("#x") || e.starts_with("#X") => {
                            u32::from_str_radix(&e[2..], 16)
                                .ok()
                                .and_then(char::from_u32)
                                .map(|c| c.to_string())
                        }
                        e if e.starts_with('#') => e[1..]
                            .parse::<u32>()
                            .ok()
                            .and_then(char::from_u32)
                            .map(|c| c.to_string()),
                        _ => None,
                    };
                    if let Some(rep) = decoded {
                        out.push_str(&rep);
                        let target = idx + semi_rel;
                        while let Some(&(ci, _)) = chars.peek() {
                            chars.next();
                            if ci == target {
                                break;
                            }
                        }
                        continue;
                    }
                }
            }
        }
        out.push(ch);
    }
    out
}

fn collapse_inline_ws(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn push_block(out: &mut String, prefix: &str) {
    push_newline_if_needed(out, 2);
    out.push_str(prefix);
}

fn push_newline_if_needed(out: &mut String, count: usize) {
    if out.is_empty() {
        return;
    }
    let existing = out.chars().rev().take_while(|c| *c == '\n').count();
    for _ in existing..count {
        out.push('\n');
    }
}

fn normalize_markdown_whitespace(raw: &str) -> String {
    let mut lines = Vec::new();
    let mut blank_run = 0usize;
    for line in raw.lines() {
        let trimmed = line.trim_end();
        if trimmed.is_empty() {
            blank_run += 1;
            if blank_run <= 1 && !lines.is_empty() {
                lines.push("");
            }
        } else {
            blank_run = 0;
            lines.push(trimmed);
        }
    }
    lines.join("\n").trim().to_string()
}

fn truncate_chars(s: &str, max_chars: usize) -> (String, bool) {
    if s.chars().count() <= max_chars {
        return (s.to_string(), false);
    }
    let truncated: String = s.chars().take(max_chars).collect();
    (format!("{truncated}\n\n...[truncated]"), true)
}

fn is_private_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || v4.is_broadcast()
                || v4.is_unspecified()
        }
        IpAddr::V6(v6) => v6.is_loopback() || v6.is_unspecified() || v6.is_unique_local(),
    }
}

fn find_obscura_binary() -> Option<PathBuf> {
    let mut candidates = Vec::new();
    for var in ["PEZO_DATA_DIR", "PREFIX"] {
        if let Some(base) = std::env::var_os(var) {
            let bin_dir = PathBuf::from(base).join("bin");
            candidates.push(bin_dir.join("obscura-runner"));
            candidates.push(bin_dir.join("obscura"));
        }
    }
    for candidate in candidates {
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    find_binary_on_path("obscura-runner").or_else(|| find_binary_on_path("obscura"))
}

fn find_binary_on_path(bin: &str) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        let candidate = dir.join(bin);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{response::Html, routing::get, Router};

    #[test]
    fn converts_bilingual_html_to_clean_markdown_and_strips_scripts() {
        let html = r#"
        <html>
          <head><title>Pezo &amp; Docs — بيزو</title><style>body{color:red}</style></head>
          <body>
            <script>alert("xss")</script>
            <h1>مرحباً في Pezo</h1>
            <p>Lightweight <strong>Rust</strong> agent with <a href="https://example.com/docs">Docs</a>.</p>
            <ul><li>Fast</li><li>Safe</li></ul>
            <pre><code>cargo test --workspace</code></pre>
          </body>
        </html>
        "#;

        let (title, md, links) = html_to_markdown(html);
        assert_eq!(title.as_deref(), Some("Pezo & Docs — بيزو"));
        assert!(md.contains("# مرحباً في Pezo"));
        assert!(md.contains("**Rust**"));
        assert!(md.contains("[Docs](https://example.com/docs)"));
        assert!(md.contains("- Fast"));
        assert!(md.contains("cargo test --workspace"));
        assert!(!md.contains("alert("));
        assert!(!md.contains("color:red"));
        assert_eq!(links.len(), 1);
    }

    #[tokio::test]
    async fn blocks_ssrf_by_default_and_fetches_http_html_cleanly() {
        let cfg = WebConfig {
            obscura_bin: None,
            timeout_secs: 10,
        };
        let strict = WebFetcher::from_config(&cfg).unwrap();
        let blocked = strict
            .fetch(&WebFetchRequest {
                url: "http://127.0.0.1:8080/secret".into(),
                render_js: false,
                max_chars: None,
            })
            .await;
        assert!(matches!(blocked, Err(PezoError::SafetyRejected(_))));

        // Local mock server with private IP allowed strictly inside test
        let app = Router::new().route(
            "/article",
            get(|| async {
                Html("<html><head><title>Test Page</title></head><body><h2>Hello Pezo</h2><p>Clean markdown output.</p></body></html>")
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });

        let mut test_fetcher = WebFetcher::from_config(&cfg).unwrap();
        test_fetcher.allow_private_ips = true;
        let res = test_fetcher
            .fetch(&WebFetchRequest {
                url: format!("http://{addr}/article"),
                render_js: true, // Falls back cleanly to HttpMarkdown if obscura not installed
                max_chars: Some(2000),
            })
            .await
            .unwrap();

        assert_eq!(res.backend, WebFetchBackend::HttpMarkdown);
        assert_eq!(res.title.as_deref(), Some("Test Page"));
        assert!(res.markdown.contains("## Hello Pezo"));
        assert!(res.markdown.contains("Clean markdown output."));
    }
}
