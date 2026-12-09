use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::time::Duration;

use base64::Engine as _;
use futures_util::StreamExt;
use scraper::{Html, Selector};
use serde::Serialize;
use serde_json::{json, Value};

use crate::error::{AppError, AppResult};

const BODY_LIMIT: usize = 2 * 1024 * 1024;
const TEXT_LIMIT: usize = 8 * 1024;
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

fn loopback_url(url: &reqwest::Url) -> bool {
    url.host_str()
        .map(|host| host.trim_matches(['[', ']']).to_ascii_lowercase())
        .is_some_and(|host| matches!(host.as_str(), "localhost" | "127.0.0.1" | "::1"))
}

fn checked_local_url(raw: &str) -> AppResult<reqwest::Url> {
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
    if loopback_url(&url) {
        return Ok(url);
    }
    checked_url(raw)
}

pub(crate) fn search_base(raw: &str) -> AppResult<String> {
    let url = checked_local_url(raw)?;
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

async fn resolve(url: &reqwest::Url, allow_local: bool) -> AppResult<(String, Vec<SocketAddr>)> {
    if !allow_local || !loopback_url(url) {
        return addresses(url).await;
    }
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
    if resolved.is_empty() || resolved.iter().any(|address| !address.ip().is_loopback()) {
        return Err(blocked(
            "The local search URL must resolve to a loopback address",
        ));
    }
    Ok((host, resolved))
}

async fn request(raw: &str) -> AppResult<(reqwest::Url, String)> {
    let (url, _, body) = request_raw(
        raw,
        Duration::from_secs(15),
        BODY_LIMIT,
        &[] as &[(&str, &str)],
        false,
    )
    .await?;
    Ok((url, String::from_utf8_lossy(&body).into_owned()))
}

async fn request_local(raw: &str) -> AppResult<(reqwest::Url, String)> {
    let (url, _, body) = request_raw(
        raw,
        Duration::from_secs(15),
        BODY_LIMIT,
        &[] as &[(&str, &str)],
        true,
    )
    .await?;
    Ok((url, String::from_utf8_lossy(&body).into_owned()))
}

async fn request_raw(
    raw: &str,
    timeout: Duration,
    limit: usize,
    headers: &[(&str, &str)],
    allow_local: bool,
) -> AppResult<(reqwest::Url, Option<String>, Vec<u8>)> {
    let mut url = if allow_local {
        checked_local_url(raw)?
    } else {
        checked_url(raw)?
    };
    for _ in 0..=MAX_REDIRECTS {
        let (host, resolved) = resolve(&url, allow_local).await?;
        let client = reqwest::Client::builder()
            .no_proxy()
            .resolve_to_addrs(&host, &resolved)
            .timeout(timeout)
            .redirect(reqwest::redirect::Policy::none())
            .user_agent(USER_AGENT)
            .build()
            .map_err(|_| unavailable())?;
        let mut builder = client.get(url.clone());
        for (name, value) in headers {
            builder = builder.header(*name, *value);
        }
        let response = builder.send().await.map_err(|_| unavailable())?;
        if response.status().is_redirection() {
            let location = response
                .headers()
                .get(reqwest::header::LOCATION)
                .and_then(|value| value.to_str().ok())
                .ok_or_else(unavailable)?;
            url = if allow_local {
                checked_local_url(
                    url.join(location)
                        .map_err(|_| blocked("The redirect target is not allowed"))?
                        .as_str(),
                )?
            } else {
                checked_url(
                    url.join(location)
                        .map_err(|_| blocked("The redirect target is not allowed"))?
                        .as_str(),
                )?
            };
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
            .is_some_and(|length| length > limit as u64)
        {
            return Err(blocked("The response is larger than the allowed size"));
        }
        let content_type = response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .map(|value| value.to_owned());
        let mut body = Vec::new();
        let mut stream = response.bytes_stream();
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(|_| unavailable())?;
            if body.len() + chunk.len() > limit {
                return Err(blocked("The response is larger than the allowed size"));
            }
            body.extend_from_slice(&chunk);
        }
        return Ok((url, content_type, body));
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

const IMAGE_LIMIT: usize = 2 * 1024 * 1024;
const IMAGE_TIMEOUT: Duration = Duration::from_secs(3);
const MAX_IMAGES: usize = 4;
const IMAGE_MIN_WIDTH: u32 = 240;
const BAD_IMAGE_WORDS: [&str; 11] = [
    "logo", "icon", "favicon", "avatar", "sprite", "badge", "pixel", "tracker", "ads", "banner",
    "spacer",
];

fn image_url_allowed(raw: &str) -> Option<String> {
    let url = checked_url(raw).ok()?;
    let path = url.path().to_lowercase();
    if [".svg", ".ico", ".gif"]
        .iter()
        .any(|ext| path.ends_with(ext))
        || path.contains(".svg.")
    {
        return None;
    }
    if junk_image_text(&path) {
        return None;
    }
    let mut words: Vec<&str> = path
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect();
    if let Some(host) = url.host_str() {
        words.extend(host.split('.').filter(|word| !word.is_empty()));
    }
    if words
        .iter()
        .any(|word| BAD_IMAGE_WORDS.contains(&word.to_lowercase().as_str()))
    {
        return None;
    }
    Some(url.to_string())
}

const JUNK_IMAGE_WORDS: [&str; 14] = [
    "order",
    "medal",
    "award",
    "emblem",
    "gerb",
    "flag",
    "map",
    "locator",
    "diagram",
    "орден",
    "медаль",
    "герб",
    "флаг",
    "схема",
];
const QUERY_STOPWORDS: [&str; 29] = [
    "фото",
    "фотография",
    "фотографии",
    "фотки",
    "картинка",
    "картинки",
    "изображение",
    "изображения",
    "район",
    "как",
    "выглядит",
    "найди",
    "найти",
    "скачать",
    "обои",
    "photo",
    "photos",
    "picture",
    "pictures",
    "image",
    "images",
    "find",
    "look",
    "what",
    "where",
    "near",
    "best",
    "show",
    "wallpaper",
];

fn image_tokens(text: &str) -> Vec<String> {
    text.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|token| !token.is_empty())
        .map(str::to_owned)
        .collect()
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b'%' && at + 2 < bytes.len() {
            let hex = |byte: u8| match byte {
                b'0'..=b'9' => Some(byte - b'0'),
                b'a'..=b'f' => Some(byte - b'a' + 10),
                b'A'..=b'F' => Some(byte - b'A' + 10),
                _ => None,
            };
            if let (Some(high), Some(low)) = (hex(bytes[at + 1]), hex(bytes[at + 2])) {
                out.push(high * 16 + low);
                at += 3;
                continue;
            }
        }
        out.push(bytes[at]);
        at += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn junk_image_text(text: &str) -> bool {
    let tokens = image_tokens(&percent_decode(text));
    if tokens.iter().any(|token| {
        JUNK_IMAGE_WORDS.iter().any(|word| {
            if *word == token {
                return true;
            }
            if token
                .strip_suffix('s')
                .is_some_and(|singular| singular == *word)
            {
                return true;
            }
            token.chars().any(is_cyrillic)
                && word.chars().count() >= 4
                && word.chars().take(4).eq(token.chars().take(4))
        })
    }) {
        return true;
    }
    tokens
        .windows(3)
        .any(|window| window == ["coat", "of", "arms"])
}

fn is_cyrillic(character: char) -> bool {
    matches!(character as u32, 0x0400..=0x04ff)
}

fn latinize(text: &str) -> String {
    text.chars()
        .map(|character| match character {
            'а' => 'a',
            'б' => 'b',
            'в' => 'v',
            'г' => 'g',
            'д' => 'd',
            'е' | 'ё' | 'э' => 'e',
            'ж' => 'z',
            'з' => 'z',
            'и' | 'й' => 'i',
            'к' => 'k',
            'л' => 'l',
            'м' => 'm',
            'н' => 'n',
            'о' => 'o',
            'п' => 'p',
            'р' => 'r',
            'с' => 's',
            'т' => 't',
            'у' => 'u',
            'ф' => 'f',
            'х' => 'h',
            'ц' => 'c',
            'ч' => 'c',
            'ш' => 's',
            'щ' => 's',
            'ъ' | 'ь' => '\0',
            'ы' => 'y',
            'ю' => 'u',
            'я' => 'a',
            other => other,
        })
        .filter(|character| *character != '\0')
        .collect()
}

fn is_query_stopword(token: &str) -> bool {
    QUERY_STOPWORDS.iter().any(|stopword| {
        if *stopword == token {
            return true;
        }
        let cyrillic = token.chars().any(is_cyrillic);
        cyrillic
            && stopword.chars().count() >= 4
            && stopword.chars().take(4).eq(token.chars().take(4))
    })
}

fn significant_terms(query: &str) -> Vec<String> {
    let mut terms: Vec<String> = Vec::new();
    for token in image_tokens(query) {
        let length = token.chars().count();
        if length < 4
            || token.chars().all(|character| character.is_ascii_digit())
            || is_query_stopword(&token)
        {
            continue;
        }
        if !terms.contains(&token) {
            terms.push(token);
        }
    }
    terms
}

fn topic_terms(query: &str) -> Vec<String> {
    let terms = significant_terms(query);
    let specific: Vec<String> = terms
        .iter()
        .filter(|term| term.chars().count() >= 5)
        .cloned()
        .collect();
    if specific.is_empty() {
        terms
    } else {
        // Longer words are the subject; four-letter Cyrillic words left in the
        // query are mostly prepositions or bare place modifiers ("сочи").
        specific
    }
}

fn term_matches_token(term: &str, token: &str) -> bool {
    let term_length = term.chars().count();
    let token_length = token.chars().count();
    if term.chars().any(is_cyrillic) || token.chars().any(is_cyrillic) {
        // Cyrillic inflects: хосты / хоста / хосте share the first four letters.
        // Four-letter words change the final letter, so compare three there.
        let take = (if term_length == 4 { 3 } else { 4 })
            .min(term_length)
            .min(token_length);
        let term_prefix: String = term.chars().take(take).collect();
        let token_prefix: String = token.chars().take(take).collect();
        if take >= 3
            && (term_prefix == token_prefix || latinize(&term_prefix) == latinize(&token_prefix))
        {
            return true;
        }
    }
    term == token || (term_length >= 4 && token.starts_with(term))
}

fn wiki_title_relevant(query: &str, title: &str) -> bool {
    let terms = topic_terms(query);
    if terms.is_empty() {
        return true;
    }
    let tokens = image_tokens(title);
    terms
        .iter()
        .any(|term| tokens.iter().any(|token| term_matches_token(term, token)))
}

fn wiki_search_query(query: &str) -> String {
    let terms = topic_terms(query);
    if terms.is_empty() {
        query.trim().to_owned()
    } else {
        terms.join(" ")
    }
}

fn image_candidate_allowed(query: &str, candidate: &ImageCandidate, relevant: bool) -> bool {
    if image_url_allowed(&candidate.url).is_none() || junk_image_text(&candidate.title) {
        return false;
    }
    !relevant || wiki_title_relevant(query, &candidate.title)
}

fn prefer_photos(candidates: &mut [ImageCandidate]) {
    candidates.sort_by_key(|candidate| {
        reqwest::Url::parse(&candidate.url)
            .ok()
            .is_some_and(|url| url.path().to_lowercase().ends_with(".png"))
    });
}

fn sniff_image(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a]) {
        return Some("image/png");
    }
    if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        return Some("image/jpeg");
    }
    if bytes.len() > 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return Some("image/webp");
    }
    None
}

fn be_u32(bytes: &[u8], at: usize) -> Option<u32> {
    bytes
        .get(at..at + 4)
        .map(|slice| u32::from_be_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

fn image_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    match sniff_image(bytes)? {
        "image/png" => Some((be_u32(bytes, 16)?, be_u32(bytes, 20)?)),
        "image/jpeg" => {
            let mut at = 2;
            while at + 9 < bytes.len() {
                if bytes[at] != 0xff {
                    at += 1;
                    continue;
                }
                let marker = bytes[at + 1];
                let length = u16::from_be_bytes([bytes[at + 2], bytes[at + 3]]) as usize;
                let is_frame = matches!(
                    marker,
                    0xc0..=0xc3 | 0xc5..=0xc7 | 0xc9..=0xcb | 0xcd..=0xcf
                );
                if is_frame {
                    let height = u16::from_be_bytes([bytes[at + 5], bytes[at + 6]]) as u32;
                    let width = u16::from_be_bytes([bytes[at + 7], bytes[at + 8]]) as u32;
                    return Some((width, height));
                }
                if length < 2 {
                    return None;
                }
                at += 2 + length;
            }
            None
        }
        "image/webp" => match bytes.get(12..16)? {
            b"VP8X" => {
                let width = 1 + u32::from_le_bytes([bytes[24], bytes[25], bytes[26], 0]);
                let height = 1 + u32::from_le_bytes([bytes[27], bytes[28], bytes[29], 0]);
                Some((width, height))
            }
            b"VP8L" => {
                let bits = u32::from_le_bytes([bytes[21], bytes[22], bytes[23], bytes[24]]);
                Some(((bits & 0x3fff) + 1, ((bits >> 14) & 0x3fff) + 1))
            }
            b"VP8 " => {
                let start = bytes.windows(3).position(|w| w == [0x9d, 0x01, 0x2a])?;
                let width = u16::from_le_bytes([*bytes.get(start + 3)?, *bytes.get(start + 4)?])
                    as u32
                    & 0x3fff;
                let height = u16::from_le_bytes([*bytes.get(start + 5)?, *bytes.get(start + 6)?])
                    as u32
                    & 0x3fff;
                Some((width, height))
            }
            _ => None,
        },
        _ => None,
    }
}

fn usable_size(width: u32, height: u32) -> bool {
    if width < IMAGE_MIN_WIDTH || height < 120 {
        return false;
    }
    let ratio = width as f32 / height as f32;
    (0.3..=3.5).contains(&ratio)
}

fn domain_of(raw: &str) -> String {
    reqwest::Url::parse(raw)
        .ok()
        .and_then(|url| {
            url.host_str()
                .map(|host| host.trim_start_matches("www.").to_owned())
        })
        .unwrap_or_default()
}

#[derive(Clone)]
struct ImageCandidate {
    url: String,
    title: String,
    page: Option<String>,
    hint_width: Option<u32>,
    hint_height: Option<u32>,
}

async fn load_image(candidate: &ImageCandidate) -> Option<Value> {
    if !image_candidate_allowed("", candidate, false) {
        return None;
    }
    if candidate
        .hint_width
        .zip(candidate.hint_height)
        .is_some_and(|(width, height)| !usable_size(width, height))
    {
        return None;
    }
    let raw = image_url_allowed(&candidate.url)?;
    let (_, content_type, body) = tokio::time::timeout(
        IMAGE_TIMEOUT,
        request_raw(
            &raw,
            IMAGE_TIMEOUT,
            IMAGE_LIMIT,
            &[("Accept", "image/*")],
            false,
        ),
    )
    .await
    .ok()?
    .ok()?;
    if content_type
        .as_deref()
        .is_some_and(|value| !value.starts_with("image/"))
    {
        return None;
    }
    let mime = sniff_image(&body)?;
    let (width, height) = image_dimensions(&body)?;
    if !usable_size(width, height) {
        return None;
    }
    let encoded = base64::engine::general_purpose::STANDARD.encode(&body);
    if encoded.len() > 3_000_000 {
        return None;
    }
    let source = candidate.page.clone().unwrap_or_else(|| raw.clone());
    Some(json!({
        "dataUrl": format!("data:{mime};base64,{encoded}"),
        "width": width,
        "height": height,
        "title": truncate(&clean(&candidate.title), 180),
        "sourceUrl": source,
        "domain": domain_of(&source),
    }))
}

fn vqd_token(html: &str) -> Option<String> {
    for marker in ["vqd=\"", "vqd=", "vqd:"] {
        if let Some(at) = html.find(marker) {
            let rest = &html[at + marker.len()..];
            let end = rest
                .find(|c: char| c == '"' || c == '&' || c == '\'' || c.is_whitespace() || c == ',')
                .unwrap_or(rest.len());
            let token = rest[..end].trim_matches('"');
            if token.len() >= 8 {
                return Some(token.to_owned());
            }
        }
    }
    None
}

fn page_images(html: &str, page: &str) -> Vec<String> {
    let document = Html::parse_document(html);
    let Ok(base) = reqwest::Url::parse(page) else {
        return Vec::new();
    };
    let mut out: Vec<String> = Vec::new();
    let mut push = |raw: &str| {
        if out.len() >= 8 {
            return;
        }
        if let Ok(resolved) = base.join(raw) {
            if let Some(url) = image_url_allowed(resolved.as_str()) {
                if !out.contains(&url) {
                    out.push(url);
                }
            }
        }
    };
    for selector in [
        "meta[property='og:image']",
        "meta[name='twitter:image']",
        "meta[name='twitter:image:src']",
    ] {
        if let Ok(selector) = Selector::parse(selector) {
            for node in document.select(&selector) {
                if let Some(content) = node.value().attr("content") {
                    push(content);
                }
            }
        }
    }
    if let Ok(selector) = Selector::parse("img") {
        for image in document.select(&selector).take(40) {
            for attribute in ["src", "data-src", "data-lazy-src"] {
                if let Some(value) = image.value().attr(attribute) {
                    push(value);
                    break;
                }
            }
        }
    }
    out
}

fn wiki_languages(query: &str) -> Vec<&'static str> {
    let cyrillic = query.chars().any(|c| matches!(c as u32, 0x0400..=0x04ff));
    if cyrillic {
        vec!["ru", "en"]
    } else {
        vec!["en"]
    }
}

async fn duckduckgo_images(query: &str) -> Vec<ImageCandidate> {
    let mut landing =
        reqwest::Url::parse("https://duckduckgo.com/").expect("static DuckDuckGo URL");
    landing
        .query_pairs_mut()
        .append_pair("q", query)
        .append_pair("iax", "images")
        .append_pair("ia", "images");
    let Ok((_, html)) = request(landing.as_str()).await else {
        return Vec::new();
    };
    let Some(vqd) = vqd_token(&html) else {
        return Vec::new();
    };
    let mut api =
        reqwest::Url::parse("https://duckduckgo.com/i.js").expect("static DuckDuckGo URL");
    api.query_pairs_mut()
        .append_pair("l", "us-en")
        .append_pair("o", "json")
        .append_pair("q", query)
        .append_pair("vqd", &vqd)
        .append_pair("f", ",,,")
        .append_pair("p", "1");
    let Ok((_, _, body)) = request_raw(
        api.as_str(),
        Duration::from_secs(4),
        BODY_LIMIT,
        &[
            ("Referer", "https://duckduckgo.com/"),
            ("Accept", "application/json"),
        ],
        false,
    )
    .await
    else {
        return Vec::new();
    };
    let Ok(value) = serde_json::from_slice::<Value>(&body) else {
        return Vec::new();
    };
    value["results"]
        .as_array()
        .map(|items| {
            items
                .iter()
                .filter_map(|item| {
                    let url = item["image"]
                        .as_str()
                        .or_else(|| item["thumbnail"].as_str())?;
                    let candidate = ImageCandidate {
                        url: url.to_owned(),
                        title: item["title"].as_str().unwrap_or_default().to_owned(),
                        page: item["url"].as_str().map(str::to_owned),
                        hint_width: item["width"].as_u64().map(|value| value as u32),
                        hint_height: item["height"].as_u64().map(|value| value as u32),
                    };
                    image_candidate_allowed(query, &candidate, false).then_some(candidate)
                })
                .take(12)
                .collect()
        })
        .unwrap_or_default()
}

async fn open_graph_images(results: &[Value]) -> Vec<ImageCandidate> {
    let fetches = results.iter().take(8).map(|item| async move {
        let page = item["url"].as_str()?;
        let (_, html) = tokio::time::timeout(Duration::from_secs(4), request(page))
            .await
            .ok()?
            .ok()?;
        let title = item["title"].as_str().unwrap_or_default().to_owned();
        Some(
            page_images(&html, page)
                .into_iter()
                .take(3)
                .filter_map(|image| {
                    let candidate = ImageCandidate {
                        url: image,
                        title: title.clone(),
                        page: Some(page.to_owned()),
                        hint_width: None,
                        hint_height: None,
                    };
                    image_candidate_allowed("", &candidate, false).then_some(candidate)
                })
                .collect::<Vec<_>>(),
        )
    });
    futures_util::future::join_all(fetches)
        .await
        .into_iter()
        .flatten()
        .flatten()
        .collect()
}

async fn searxng_images(base: &str, query: &str) -> Vec<ImageCandidate> {
    let Ok(mut url) = checked_local_url(&format!("{}/search", base.trim_end_matches('/'))) else {
        return Vec::new();
    };
    url.query_pairs_mut()
        .append_pair("q", query)
        .append_pair("format", "json")
        .append_pair("categories", "images");
    let Ok((_, body)) = request_local(url.as_str()).await else {
        return Vec::new();
    };
    let Ok(value) = serde_json::from_str::<Value>(&body) else {
        return Vec::new();
    };
    value["results"]
        .as_array()
        .map(|items| {
            items
                .iter()
                .filter_map(|item| {
                    let image = item["img_src"]
                        .as_str()
                        .or_else(|| item["thumbnail_src"].as_str())?;
                    let candidate = ImageCandidate {
                        url: image.to_owned(),
                        title: item["title"].as_str().unwrap_or_default().to_owned(),
                        page: item["url"].as_str().map(str::to_owned),
                        hint_width: item["width"].as_u64().map(|value| value as u32),
                        hint_height: item["height"].as_u64().map(|value| value as u32),
                    };
                    image_candidate_allowed(query, &candidate, false).then_some(candidate)
                })
                .take(12)
                .collect()
        })
        .unwrap_or_default()
}

async fn wikipedia_images(query: &str) -> Vec<ImageCandidate> {
    let mut out = Vec::new();
    let search = wiki_search_query(query);
    for lang in wiki_languages(query) {
        let mut url = reqwest::Url::parse(&format!("https://{lang}.wikipedia.org/w/api.php"))
            .expect("static Wikipedia URL");
        url.query_pairs_mut()
            .append_pair("action", "query")
            .append_pair("format", "json")
            .append_pair("generator", "search")
            .append_pair("gsrsearch", &search)
            .append_pair("gsrlimit", "4")
            .append_pair("prop", "pageimages|info")
            .append_pair("inprop", "url")
            .append_pair("piprop", "thumbnail")
            .append_pair("pithumbsize", "1280");
        let Ok((_, body)) = request(url.as_str()).await else {
            continue;
        };
        let Ok(value) = serde_json::from_str::<Value>(&body) else {
            continue;
        };
        let Some(pages) = value["query"]["pages"].as_object() else {
            continue;
        };
        out.extend(pages.values().filter_map(|page| {
            let image = page["thumbnail"]["source"].as_str()?;
            let candidate = ImageCandidate {
                url: image.to_owned(),
                title: page["title"].as_str().unwrap_or_default().to_owned(),
                page: page["fullurl"].as_str().map(str::to_owned),
                hint_width: page["thumbnail"]["width"]
                    .as_u64()
                    .map(|value| value as u32),
                hint_height: page["thumbnail"]["height"]
                    .as_u64()
                    .map(|value| value as u32),
            };
            image_candidate_allowed(query, &candidate, true).then_some(candidate)
        }));
        if out.len() < 3 {
            out.extend(wiki_article_images(lang, query, &search).await);
        }
        if out.len() >= 4 {
            break;
        }
    }
    out
}

async fn wiki_article_images(lang: &str, query: &str, search: &str) -> Vec<ImageCandidate> {
    let Ok(mut list_url) = reqwest::Url::parse(&format!("https://{lang}.wikipedia.org/w/api.php"))
    else {
        return Vec::new();
    };
    list_url
        .query_pairs_mut()
        .append_pair("action", "query")
        .append_pair("format", "json")
        .append_pair("generator", "search")
        .append_pair("gsrsearch", search)
        .append_pair("gsrlimit", "5")
        .append_pair("prop", "images")
        .append_pair("imlimit", "50");
    let Ok((_, body)) = request(list_url.as_str()).await else {
        return Vec::new();
    };
    let Ok(value) = serde_json::from_str::<Value>(&body) else {
        return Vec::new();
    };
    let files: Vec<String> = value["query"]["pages"]
        .as_object()
        .map(|pages| {
            pages
                .values()
                .filter(|page| {
                    wiki_title_relevant(query, page["title"].as_str().unwrap_or_default())
                })
                .filter_map(|page| page["images"].as_array())
                .flatten()
                .filter_map(|image| image["title"].as_str())
                .filter(|title| {
                    let lower = title.to_ascii_lowercase();
                    [".jpg", ".jpeg", ".png", ".webp"]
                        .iter()
                        .any(|extension| lower.ends_with(extension))
                })
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    if files.is_empty() {
        return Vec::new();
    }
    let Ok(mut info_url) = reqwest::Url::parse(&format!("https://{lang}.wikipedia.org/w/api.php"))
    else {
        return Vec::new();
    };
    info_url
        .query_pairs_mut()
        .append_pair("action", "query")
        .append_pair("format", "json")
        .append_pair("titles", &files.join("|"))
        .append_pair("prop", "imageinfo")
        .append_pair("iiprop", "url")
        .append_pair("iiurlwidth", "1280");
    let Ok((_, body)) = request(info_url.as_str()).await else {
        return Vec::new();
    };
    let Ok(value) = serde_json::from_str::<Value>(&body) else {
        return Vec::new();
    };
    value["query"]["pages"]
        .as_object()
        .map(|pages| {
            pages
                .values()
                .filter_map(|page| {
                    let info = &page["imageinfo"][0];
                    let url = info["thumburl"].as_str().or_else(|| info["url"].as_str())?;
                    let candidate = ImageCandidate {
                        url: url.to_owned(),
                        title: page["title"]
                            .as_str()
                            .unwrap_or_default()
                            .trim_start_matches("File:")
                            .replace('_', " "),
                        page: info["descriptionurl"].as_str().map(str::to_owned),
                        hint_width: None,
                        hint_height: None,
                    };
                    image_candidate_allowed(query, &candidate, true).then_some(candidate)
                })
                .collect()
        })
        .unwrap_or_default()
}

async fn commons_images(query: &str) -> Vec<ImageCandidate> {
    let mut url =
        reqwest::Url::parse("https://commons.wikimedia.org/w/api.php").expect("static Commons URL");
    url.query_pairs_mut()
        .append_pair("action", "query")
        .append_pair("format", "json")
        .append_pair("generator", "search")
        .append_pair("gsrsearch", &format!("{query} filetype:bitmap"))
        .append_pair("gsrnamespace", "6")
        .append_pair("gsrlimit", "6")
        .append_pair("prop", "imageinfo")
        .append_pair("iiprop", "url")
        .append_pair("iiurlwidth", "1280");
    let Ok((_, body)) = request(url.as_str()).await else {
        return Vec::new();
    };
    let Ok(value) = serde_json::from_str::<Value>(&body) else {
        return Vec::new();
    };
    value["query"]["pages"]
        .as_object()
        .map(|pages| {
            pages
                .values()
                .filter_map(|page| {
                    let info = &page["imageinfo"][0];
                    let image = info["thumburl"].as_str().or_else(|| info["url"].as_str())?;
                    let candidate = ImageCandidate {
                        url: image.to_owned(),
                        title: page["title"]
                            .as_str()
                            .unwrap_or_default()
                            .trim_start_matches("File:")
                            .to_owned(),
                        page: info["descriptionurl"].as_str().map(str::to_owned),
                        hint_width: None,
                        hint_height: None,
                    };
                    image_candidate_allowed(query, &candidate, true).then_some(candidate)
                })
                .collect()
        })
        .unwrap_or_default()
}

async fn openverse_images(query: &str) -> Vec<ImageCandidate> {
    let mut url =
        reqwest::Url::parse("https://api.openverse.org/v1/images/").expect("static Openverse URL");
    url.query_pairs_mut()
        .append_pair("q", query)
        .append_pair("page_size", "8");
    let Ok((_, _, body)) = request_raw(
        url.as_str(),
        Duration::from_secs(4),
        BODY_LIMIT,
        &[("Accept", "application/json")],
        false,
    )
    .await
    else {
        return Vec::new();
    };
    let Ok(value) = serde_json::from_slice::<Value>(&body) else {
        return Vec::new();
    };
    value["results"]
        .as_array()
        .map(|items| {
            items
                .iter()
                .filter_map(|item| {
                    let image = item["thumbnail"]
                        .as_str()
                        .or_else(|| item["url"].as_str())?;
                    let candidate = ImageCandidate {
                        url: image.to_owned(),
                        title: item["title"].as_str().unwrap_or_default().to_owned(),
                        page: item["foreign_landing_url"]
                            .as_str()
                            .or_else(|| item["detail_url"].as_str())
                            .map(str::to_owned),
                        hint_width: item["width"].as_u64().map(|value| value as u32),
                        hint_height: item["height"].as_u64().map(|value| value as u32),
                    };
                    image_candidate_allowed(query, &candidate, false).then_some(candidate)
                })
                .take(8)
                .collect()
        })
        .unwrap_or_default()
}

async fn images_for(query: &str, searxng: Option<&str>, results: &[Value]) -> Vec<Value> {
    let mut candidates = match searxng.map(str::trim).filter(|url| !url.is_empty()) {
        Some(base) => searxng_images(base, query).await,
        None => duckduckgo_images(query).await,
    };
    candidates.extend(wikipedia_images(query).await);
    if candidates.len() < 6 {
        candidates.extend(commons_images(query).await);
    }
    if candidates.len() < 6 {
        candidates.extend(open_graph_images(results).await);
    }
    if candidates.len() < 4 {
        candidates.extend(openverse_images(query).await);
    }
    candidates.retain(|candidate| image_candidate_allowed(query, candidate, false));
    prefer_photos(&mut candidates);
    let mut seen_urls = std::collections::HashSet::new();
    let mut per_domain = std::collections::HashMap::new();
    candidates.retain(|candidate| {
        if !seen_urls.insert(candidate.url.clone()) {
            return false;
        }
        let source = candidate
            .page
            .clone()
            .unwrap_or_else(|| domain_of(&candidate.url));
        let count = per_domain.entry(source).or_insert(0);
        *count += 1;
        *count <= 2
    });
    let loaded = futures_util::future::join_all(candidates.iter().take(20).map(load_image)).await;
    loaded.into_iter().flatten().take(MAX_IMAGES).collect()
}

pub(crate) async fn search(
    query: &str,
    searxng: Option<&str>,
    with_images: bool,
) -> AppResult<Value> {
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
    let images = if with_images {
        images_for(query, searxng, &results).await
    } else {
        Vec::new()
    };
    Ok(json!({ "query": query, "results": results, "images": images }))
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
    let mut url = checked_local_url(&format!("{}/search", base.trim_end_matches('/')))?;
    url.query_pairs_mut()
        .append_pair("q", query)
        .append_pair("format", "json");
    let (_, body) = request_local(url.as_str()).await?;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_logos_icons_and_trackers() {
        for url in [
            "https://cdn.example.com/logo.png",
            "https://example.com/favicon.ico",
            "https://example.com/img/avatar/1.jpg",
            "https://example.com/sprite.svg",
            "https://example.com/badge.gif",
            "https://example.com/pixel?tracker=1",
            "https://example.com/ad-banner.jpg",
        ] {
            assert!(image_url_allowed(url).is_none(), "should reject {url}");
        }
    }

    #[test]
    fn keeps_regular_photo_urls() {
        for url in [
            "https://images.example.com/2026/12/starship-launch.jpg",
            "https://cdn.example.com/photo.webp?w=1280",
            "https://example.com/assets/moscow-weather.png",
        ] {
            assert!(image_url_allowed(url).is_some(), "should keep {url}");
        }
    }

    #[test]
    fn sniffs_real_image_types() {
        let png = png_bytes(1200, 800);
        assert_eq!(sniff_image(&png), Some("image/png"));
        assert_eq!(image_dimensions(&png), Some((1200, 800)));
        assert_eq!(sniff_image(b"<html>nope</html>"), None);
    }

    #[test]
    fn reads_jpeg_dimensions() {
        let jpeg = jpeg_bytes(1600, 900);
        assert_eq!(sniff_image(&jpeg), Some("image/jpeg"));
        assert_eq!(image_dimensions(&jpeg), Some((1600, 900)));
    }

    #[tokio::test]
    #[ignore = "network"]
    async fn live_image_search_returns_valid_previews() {
        let value = search("SpaceX Starship launch", None, true)
            .await
            .expect("search works");
        let images = value["images"].as_array().expect("images array");
        println!("live images: {}", images.len());
        for image in images {
            let width = image["width"].as_u64().unwrap_or_default();
            let height = image["height"].as_u64().unwrap_or_default();
            assert!(usable_size(width as u32, height as u32));
            assert!(image["dataUrl"]
                .as_str()
                .is_some_and(|url| url.starts_with("data:image/")));
            println!(
                "{} {}x{} {}",
                image["domain"], width, height, image["sourceUrl"]
            );
        }
    }

    #[tokio::test]
    #[ignore = "network"]
    async fn live_russian_image_search_returns_photos() {
        for query in ["фото хосты район сочи", "Moscow weather"] {
            let value = search(query, None, true).await.expect("search works");
            let images = value["images"].as_array().expect("images array");
            println!("{query}: {} images", images.len());
            if let Some(first) = images.first() {
                println!(
                    "first: {} | {} | {}",
                    first["title"], first["domain"], first["sourceUrl"]
                );
            }
            assert!(!images.is_empty(), "expected an image for {query}");
            for image in images {
                assert!(image["width"].as_u64().unwrap_or_default() >= 240);
                assert!(image["dataUrl"]
                    .as_str()
                    .is_some_and(|url| url.starts_with("data:image/")));
            }
        }
    }

    #[test]
    fn rejects_small_or_extreme_banners() {
        assert!(usable_size(1200, 800));
        assert!(!usable_size(220, 800), "narrow images are thumbnails");
        assert!(!usable_size(2000, 200), "banners are too wide");
        assert!(!usable_size(200, 2000), "columns are too tall");
        assert!(!usable_size(0, 0));
    }

    #[test]
    fn page_images_collects_meta_and_content_images() {
        let html = r#"<html><head><meta property="og:image" content="/hero.jpg"></head>
            <body>
              <img src="/photos/one.jpg">
              <img data-src="https://cdn.example.com/photos/two.webp">
              <img src="/logo.png">
              <img src="data:image/png;base64,AAAA">
            </body></html>"#;
        let images = page_images(html, "https://example.com/post");
        assert!(images[0].ends_with("hero.jpg"));
        assert!(images.contains(&"https://cdn.example.com/photos/two.webp".to_owned()));
        assert!(!images.iter().any(|url| url.contains("logo")));
        assert!(!images.iter().any(|url| url.starts_with("data:")));
    }

    #[test]
    fn russian_queries_use_russian_wikipedia() {
        assert_eq!(wiki_languages("фото хосты район сочи"), vec!["ru", "en"]);
        assert_eq!(wiki_languages("SpaceX Starship"), vec!["en"]);
    }

    #[test]
    fn rejects_heraldry_and_medal_images() {
        for text in [
            "Order of the Patriotic War",
            "Medal for the Defence of Sochi",
            "Award ceremony photo",
            "Coat_of_Arms_of_Sochi",
            "Emblem of the city",
            "Sochi gerb",
            "Flag of Sochi",
            "Sochi map",
            "Locator map of Sochi",
            "District diagram",
            "Орден Отечественной войны",
            "Медаль за оборону",
            "Герб Сочи",
            "Флаг Сочи",
            "Схема района",
        ] {
            assert!(junk_image_text(text), "should reject {text}");
        }
        for url in [
            "https://upload.wikimedia.org/wikipedia/commons/Order_of_the_Patriotic_War.png",
            "https://upload.wikimedia.org/wikipedia/commons/Medal_defence.png",
            "https://upload.wikimedia.org/wikipedia/commons/Coat_of_Arms_of_Sochi.png",
            "https://upload.wikimedia.org/wikipedia/commons/Flag_of_Sochi.png",
            "https://upload.wikimedia.org/wikipedia/commons/Sochi_map.png",
            "https://upload.wikimedia.org/wikipedia/commons/Locator_diagram.png",
            "https://upload.wikimedia.org/wikipedia/commons/Khost_in_Afghanistan.svg.png",
            "https://upload.wikimedia.org/wikipedia/commons/%D0%9E%D1%80%D0%B4%D0%B5%D0%BD_%D0%9E%D1%82%D0%B5%D1%87%D0%B5%D1%81%D1%82%D0%B2%D0%B5%D0%BD%D0%BD%D0%BE%D0%B9_%D0%B2%D0%BE%D0%B9%D0%BD%D1%8B.png",
        ] {
            assert!(image_url_allowed(url).is_none(), "should reject {url}");
        }
        for text in [
            "Хоста Зибольда",
            "Hosta sieboldiana",
            "Starship launch",
            "Moscow weather",
        ] {
            assert!(!junk_image_text(text), "should keep {text}");
        }
    }

    #[test]
    fn ignores_irrelevant_wikipedia_articles() {
        assert!(!wiki_title_relevant(
            "фото хосты район сочи",
            "История Сочи"
        ));
        assert!(wiki_title_relevant("фото хосты район сочи", "Хоста"));
        assert!(wiki_title_relevant(
            "фото хосты район сочи",
            "Hosta sieboldiana"
        ));
        assert!(wiki_title_relevant("SpaceX Starship", "SpaceX Starship"));
        assert!(wiki_title_relevant(
            "SpaceX Starship",
            "Starship flight test"
        ));
        assert!(wiki_title_relevant("фото розы", "Роза"));
        assert!(!wiki_title_relevant("фото розы", "История Сочи"));
        assert_eq!(wiki_search_query("фото хосты район сочи"), "хосты");
        assert_eq!(wiki_search_query("SpaceX Starship"), "spacex starship");
    }

    #[test]
    fn keeps_hosta_photo_candidate() {
        let candidate = ImageCandidate {
            url: "https://upload.wikimedia.org/wikipedia/commons/Hosta_sieboldiana.jpg".to_owned(),
            title: "Хоста Зибольда".to_owned(),
            page: Some("https://ru.wikipedia.org/wiki/Хоста".to_owned()),
            hint_width: Some(1280),
            hint_height: Some(960),
        };
        assert!(image_candidate_allowed(
            "фото хосты район сочи",
            &candidate,
            true
        ));
    }

    #[test]
    fn keeps_space_com_hero_for_english_query() {
        let candidate = ImageCandidate {
            url: "https://cdn.mos.cms.futurecdn.net/starship-launch.jpg".to_owned(),
            title: "SpaceX Starship launch".to_owned(),
            page: Some("https://www.space.com/spacex-starship".to_owned()),
            hint_width: Some(1600),
            hint_height: Some(900),
        };
        assert!(image_candidate_allowed(
            "SpaceX Starship",
            &candidate,
            false
        ));
    }

    #[test]
    fn orders_png_candidates_after_photos() {
        let candidate = |url: &str| ImageCandidate {
            url: url.to_owned(),
            title: "Hosta".to_owned(),
            page: None,
            hint_width: None,
            hint_height: None,
        };
        let mut candidates = vec![
            candidate("https://example.com/hosta-logo.png"),
            candidate("https://example.com/hosta.jpg"),
            candidate("https://example.com/hosta-2.png"),
            candidate("https://example.com/hosta.webp"),
        ];
        prefer_photos(&mut candidates);
        assert!(candidates[0].url.ends_with(".jpg"));
        assert!(candidates[1].url.ends_with(".webp"));
        assert!(candidates[2].url.ends_with(".png"));
        assert!(candidates[3].url.ends_with(".png"));
    }

    #[test]
    fn page_images_drop_medal_links() {
        let html = r#"<html><head>
              <meta property="og:image" content="/medal/Order_of_the_Patriotic_War.png">
            </head><body>
              <img src="/photos/hosta.jpg">
            </body></html>"#;
        let images = page_images(html, "https://example.com/sochi");
        assert_eq!(images, vec!["https://example.com/photos/hosta.jpg"]);
    }

    fn png_bytes(width: u32, height: u32) -> Vec<u8> {
        let mut bytes = b"\x89PNG\r\n\x1a\n".to_vec();
        bytes.extend_from_slice(&13u32.to_be_bytes());
        bytes.extend_from_slice(b"IHDR");
        bytes.extend_from_slice(&width.to_be_bytes());
        bytes.extend_from_slice(&height.to_be_bytes());
        bytes.extend_from_slice(&[8, 6, 0, 0, 0]);
        bytes
    }

    fn jpeg_bytes(width: u16, height: u16) -> Vec<u8> {
        let mut bytes = vec![0xff, 0xd8, 0xff, 0xe0, 0x00, 0x04, 0x00, 0x00];
        bytes.extend_from_slice(&[0xff, 0xc0, 0x00, 0x11, 0x08]);
        bytes.extend_from_slice(&height.to_be_bytes());
        bytes.extend_from_slice(&width.to_be_bytes());
        bytes.extend_from_slice(&[0x03, 0x01, 0x11, 0x00]);
        bytes
    }
}
