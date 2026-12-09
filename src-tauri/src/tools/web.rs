use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::time::Duration;

use futures_util::StreamExt;
use scraper::{Html, Selector};
use serde::Serialize;
use serde_json::{json, Value};

use crate::error::{AppError, AppResult};

const BODY_LIMIT: usize = 2 * 1024 * 1024;
const TEXT_LIMIT: usize = 12 * 1024;
const MAX_REDIRECTS: usize = 3;
const USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 Toku/0.1";

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Page {
    pub url: String,
    pub title: String,
    pub text: String,
    pub truncated: bool,
}

fn blocked(message: &str) -> AppError {
    AppError::new("web_blocked", message, false)
}

fn unavailable() -> AppError {
    AppError::new("web_unavailable", "The web page could not be loaded", true)
}

fn public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => public_v4(ip),
        IpAddr::V6(ip) => public_v6(ip),
    }
}

fn public_v4(ip: Ipv4Addr) -> bool {
    let octets = ip.octets();
    !ip.is_unspecified()
        && !ip.is_loopback()
        && !ip.is_private()
        && !ip.is_link_local()
        && !ip.is_broadcast()
        && !ip.is_multicast()
        && !ip.is_documentation()
        && octets[0] != 0
        && !(octets[0] == 100 && (64..=127).contains(&octets[1]))
        && !(octets[0] == 192 && octets[1] == 0 && octets[2] == 0)
        && !(octets[0] == 192 && octets[1] == 88 && octets[2] == 99)
        && !(octets[0] == 198 && (octets[1] == 18 || octets[1] == 19))
        && octets[0] < 240
}

fn public_v6(ip: Ipv6Addr) -> bool {
    if let Some(mapped) = ip.to_ipv4_mapped() {
        return public_v4(mapped);
    }
    let segments = ip.segments();
    (segments[0] & 0xe000) == 0x2000
        && !(segments[0] == 0x2001 && segments[1] < 0x0200)
        && !(segments[0] == 0x2001 && segments[1] == 0x0db8)
        && segments[0] != 0x2002
        && (segments[0] & 0xfff0) != 0x3ff0
}

fn checked_url(raw: &str) -> AppResult<reqwest::Url> {
    if raw.len() > 4096 {
        return Err(blocked("The URL is too long"));
    }
    let url = reqwest::Url::parse(raw).map_err(|_| blocked("Enter a valid http or https URL"))?;
    if !matches!(url.scheme(), "http" | "https")
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err(blocked("Only public http and https URLs are allowed"));
    }
    if url
        .host_str()
        .and_then(|host| host.trim_matches(['[', ']']).parse::<IpAddr>().ok())
        .is_some_and(|ip| !public_ip(ip))
    {
        return Err(blocked(
            "Local, private, and metadata network addresses are blocked",
        ));
    }
    if !matches!(url.port_or_known_default(), Some(80) | Some(443)) {
        return Err(blocked("Only standard web ports are allowed"));
    }
    Ok(url)
}

pub(crate) fn search_base(raw: &str) -> AppResult<String> {
    let url = checked_url(raw)?;
    if url.query().is_some() || url.fragment().is_some() {
        return Err(blocked(
            "Enter the base SearXNG URL without query parameters or a fragment",
        ));
    }
    Ok(url.to_string().trim_end_matches('/').into())
}

async fn addresses(url: &reqwest::Url) -> AppResult<(String, Vec<SocketAddr>)> {
    let host = url
        .host_str()
        .ok_or_else(|| blocked("The URL has no host"))?
        .trim_matches(['[', ']'])
        .to_owned();
    let port = url.port_or_known_default().unwrap_or(443);
    let resolved = tokio::time::timeout(
        Duration::from_secs(5),
        tokio::net::lookup_host((host.as_str(), port)),
    )
    .await
    .map_err(|_| blocked("DNS lookup timed out"))?
    .map_err(|_| blocked("The host could not be resolved"))?
    .collect::<Vec<_>>();
    if resolved.is_empty() || resolved.iter().any(|address| !public_ip(address.ip())) {
        return Err(blocked(
            "Local, private, and metadata network addresses are blocked",
        ));
    }
    Ok((host, resolved))
}

async fn request(raw: &str) -> AppResult<(reqwest::Url, String)> {
    let mut url = checked_url(raw)?;
    for _ in 0..=MAX_REDIRECTS {
        let (host, resolved) = addresses(&url).await?;
        let client = reqwest::Client::builder()
            .no_proxy()
            .resolve_to_addrs(&host, &resolved)
            .timeout(Duration::from_secs(15))
            .redirect(reqwest::redirect::Policy::none())
            .user_agent(USER_AGENT)
            .build()
            .map_err(|_| unavailable())?;
        let response = client
            .get(url.clone())
            .send()
            .await
            .map_err(|_| unavailable())?;
        if response.status().is_redirection() {
            let location = response
                .headers()
                .get(reqwest::header::LOCATION)
                .and_then(|value| value.to_str().ok())
                .ok_or_else(unavailable)?;
            url = checked_url(
                url.join(location)
                    .map_err(|_| blocked("The redirect target is not allowed"))?
                    .as_str(),
            )?;
            continue;
        }
        if !response.status().is_success() {
            return Err(AppError::new(
                "web_status",
                format!("The site returned HTTP {}", response.status().as_u16()),
                true,
            ));
        }
        if response
            .content_length()
            .is_some_and(|length| length > BODY_LIMIT as u64)
        {
            return Err(blocked("The page is larger than 2 MiB"));
        }
        let mut body = Vec::new();
        let mut stream = response.bytes_stream();
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(|_| unavailable())?;
            if body.len() + chunk.len() > BODY_LIMIT {
                return Err(blocked("The page is larger than 2 MiB"));
            }
            body.extend_from_slice(&chunk);
        }
        return Ok((url, String::from_utf8_lossy(&body).into_owned()));
    }
    Err(blocked("The page redirected too many times"))
}

pub(crate) async fn fetch(raw: &str) -> AppResult<Page> {
    let (url, html) = request(raw).await?;
    let document = Html::parse_document(&html);
    let title = Selector::parse("title")
        .ok()
        .and_then(|selector| document.select(&selector).next())
        .map(|node| clean(&node.text().collect::<String>()))
        .filter(|title| !title.is_empty())
        .unwrap_or_else(|| url.host_str().unwrap_or("Web page").to_owned());
    let body = Selector::parse("body")
        .ok()
        .and_then(|selector| document.select(&selector).next())
        .map(|node| {
            let mut body = String::new();
            for descendant in node.descendants() {
                let Some(text) = descendant.value().as_text() else {
                    continue;
                };
                if descendant.ancestors().any(|ancestor| {
                    ancestor.value().as_element().is_some_and(|element| {
                        matches!(
                            element.name(),
                            "script" | "style" | "noscript" | "template" | "svg"
                        ) || element.attr("hidden").is_some()
                    })
                }) {
                    continue;
                }
                body.push_str(text);
                body.push(' ');
            }
            clean(&body)
        })
        .unwrap_or_else(|| clean(&html));
    let truncated = body.len() > TEXT_LIMIT;
    let text = truncate(&body, TEXT_LIMIT);
    Ok(Page {
        url: url.to_string(),
        title: truncate(&title, 300),
        text,
        truncated,
    })
}

fn clean(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn truncate(text: &str, limit: usize) -> String {
    if text.len() <= limit {
        return text.to_owned();
    }
    let mut end = limit;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_owned()
}

pub(crate) async fn search(query: &str, searxng: Option<&str>) -> AppResult<Value> {
    let query = query.trim();
    if query.is_empty() || query.len() > 512 {
        return Err(AppError::new(
            "web_invalid",
            "Search text must be between 1 and 512 bytes",
            false,
        ));
    }
    let results = match searxng.map(str::trim).filter(|url| !url.is_empty()) {
        Some(base) => searxng_results(base, query).await?,
        None => duckduckgo_results(query).await?,
    };
    Ok(json!({ "query": query, "results": results }))
}

async fn duckduckgo_results(query: &str) -> AppResult<Vec<Value>> {
    let mut url =
        reqwest::Url::parse("https://html.duckduckgo.com/html/").map_err(|_| unavailable())?;
    url.query_pairs_mut().append_pair("q", query);
    let (_, html) = request(url.as_str()).await?;
    let document = Html::parse_document(&html);
    let result_selector = Selector::parse(".result").map_err(|_| unavailable())?;
    let link_selector = Selector::parse(".result__a").map_err(|_| unavailable())?;
    let snippet_selector = Selector::parse(".result__snippet").map_err(|_| unavailable())?;
    let mut results = Vec::new();
    for result in document.select(&result_selector) {
        if results.len() >= 8 {
            break;
        }
        let Some(link) = result.select(&link_selector).next() else {
            continue;
        };
        let title = clean(&link.text().collect::<String>());
        let href = link.value().attr("href").unwrap_or_default();
        let Some(url) = result_url(href) else {
            continue;
        };
        if title.is_empty() {
            continue;
        }
        let snippet = result
            .select(&snippet_selector)
            .next()
            .map(|node| clean(&node.text().collect::<String>()))
            .unwrap_or_default();
        results.push(json!({
            "title": truncate(&title, 300),
            "url": url,
            "snippet": truncate(&snippet, 500),
        }));
    }
    Ok(results)
}

fn result_url(href: &str) -> Option<String> {
    let base = reqwest::Url::parse("https://duckduckgo.com").ok()?;
    let url = base.join(href).ok()?;
    let target = url
        .query_pairs()
        .find(|(key, _)| key == "uddg")
        .map(|(_, value)| value.into_owned())
        .unwrap_or_else(|| url.to_string());
    checked_url(&target).ok().map(|target| target.to_string())
}

async fn searxng_results(base: &str, query: &str) -> AppResult<Vec<Value>> {
    let mut url = checked_url(&format!("{}/search", base.trim_end_matches('/')))?;
    url.query_pairs_mut()
        .append_pair("q", query)
        .append_pair("format", "json");
    let (_, body) = request(url.as_str()).await?;
    let value: Value = serde_json::from_str(&body).map_err(|_| unavailable())?;
    let mut results = Vec::new();
    if let Some(items) = value["results"].as_array() {
        for item in items.iter().take(8) {
            let Some(link) = item["url"].as_str().and_then(|link| checked_url(link).ok()) else {
                continue;
            };
            results.push(json!({
                "title": truncate(&clean(item["title"].as_str().unwrap_or_default()), 300),
                "url": link.as_str(),
                "snippet": truncate(&clean(item["content"].as_str().unwrap_or_default()), 500),
            }));
        }
    }
    Ok(results)
}
