//! Basic-tier translation, called from this computer.
//!
//! Bing, Google, PONS, Linguee, and MyMemory are tried one after another.
//! Nothing is sent through the Tip server. After each run the fastest success
//! is moved to the front; the order is not shown. A failure sinks that
//! interface behind the ones that have not been measured yet.
//!
//! PONS and Linguee are dictionaries, so a sentence skips them instead of
//! waiting on a page that will not have an entry. Unit tests never open a
//! connection.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use std::time::Instant;
#[cfg(not(test))]
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager, Runtime};

use super::{TranslateRequest, TranslateResponse};

const ENGINES: &[(&str, &str)] = &[
    ("bing", "Bing"),
    ("google", "Google"),
    ("pons", "PONS"),
    ("linguee", "Linguee"),
    ("mymemory", "MyMemory"),
];

/// Unmeasured interfaces stay in the default order, ahead of a recorded failure.
const UNKNOWN: u32 = 10_000;
const FAILED: u32 = 60_000;
#[cfg(not(test))]
const BODY_LIMIT: u64 = 512 * 1024;
#[cfg(not(test))]
const USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36";

static FILE: OnceLock<PathBuf> = OnceLock::new();
static RANKS: OnceLock<Mutex<BTreeMap<String, u32>>> = OnceLock::new();

pub fn init<R: Runtime>(app: &AppHandle<R>) {
    if let Ok(dir) = app.path().app_config_dir() {
        let _ = FILE.set(dir.join("free-engines.json"));
    }
}

pub fn translate(request: &TranslateRequest<'_>) -> Result<TranslateResponse, String> {
    let text = request.text.trim();
    if text.is_empty() {
        return Err("没有可翻译的文字".into());
    }
    if text.chars().count() > 8_000 {
        return Err("文字太长，基础翻译一次最多 8000 字".into());
    }
    for id in current_order() {
        let started = Instant::now();
        match attempt(id, request) {
            Attempt::Ready(translated) => {
                let ms = started.elapsed().as_millis().min(59_000).max(1) as u32;
                record(id, ms);
                eprintln!("[tip] 基础翻译 {id} {ms}ms");
                return Ok(TranslateResponse {
                    text: translated,
                    engine_id: id.to_string(),
                    profile_name: label(id),
                    used_backup: false,
                });
            }
            Attempt::Failed => record(id, FAILED + index_of(id) as u32),
            Attempt::Skipped => {}
        }
    }
    eprintln!("[tip] 基础翻译都不可用");
    Err("基础翻译暂时不可用。这些接口从本机直接请求，稳定与否取决于自身网络环境".into())
}

enum Attempt {
    Ready(String),
    Failed,
    Skipped,
}

fn attempt(id: &str, request: &TranslateRequest<'_>) -> Attempt {
    let result = match id {
        "bing" => bing(request),
        "google" => google(request),
        "pons" => dictionary(request, true),
        "linguee" => dictionary(request, false),
        "mymemory" => mymemory(request),
        _ => return Attempt::Skipped,
    };
    match result {
        Ok(text) => Attempt::Ready(text),
        Err(Outcome::Skip) => Attempt::Skipped,
        Err(Outcome::Fail) => Attempt::Failed,
    }
}

#[derive(Debug)]
enum Outcome {
    Skip,
    Fail,
}

fn bing(request: &TranslateRequest<'_>) -> Result<String, Outcome> {
    let raw = live_get("https://edge.microsoft.com/translate/auth")?;
    let token = parse_bing_token(&raw)?;
    let url = super::microsoft::translate_url(request.source_lang, request.target_lang).map_err(|_| Outcome::Fail)?;
    let body = super::microsoft::translate_body(request.text);
    let raw = live_post(&url, &body, Some(token.trim()))?;
    super::microsoft::parse_translate_response(&raw).map_err(|_| Outcome::Fail)
}

fn google(request: &TranslateRequest<'_>) -> Result<String, Outcome> {
    let target = google_code(request.target_lang, false)?;
    let source = google_code(request.source_lang, true).unwrap_or_else(|_| "auto".to_string());
    let url = format!(
        "https://translate.googleapis.com/translate_a/single?client=gtx&sl={source}&tl={target}&dt=t&q={}",
        encode(request.text)
    );
    let raw = live_get(&url)?;
    parse_google(&raw).map_err(|_| Outcome::Fail)
}

fn mymemory(request: &TranslateRequest<'_>) -> Result<String, Outcome> {
    if request.text.chars().count() > 450 {
        return Err(Outcome::Skip);
    }
    let source = memory_source(request.source_lang, request.target_lang, request.text);
    let target = memory_code(request.target_lang).ok_or(Outcome::Fail)?;
    if source == target {
        return Err(Outcome::Fail);
    }
    let url = format!(
        "https://api.mymemory.translated.net/get?q={}&langpair={}",
        encode(request.text),
        encode(&format!("{source}|{target}"))
    );
    let raw = live_get(&url)?;
    parse_mymemory(&raw).map_err(|_| Outcome::Fail)
}

fn dictionary(request: &TranslateRequest<'_>, pons: bool) -> Result<String, Outcome> {
    if sentence(request.text) {
        return Err(Outcome::Skip);
    }
    let source = dict_name(request.source_lang, request.text).ok_or(Outcome::Fail)?;
    let target = dict_name(request.target_lang, "").ok_or(Outcome::Fail)?;
    if source == target {
        return Err(Outcome::Fail);
    }
    let query = encode(request.text);
    let url = if pons {
        format!("https://en.pons.com/translate/{source}-{target}/{query}")
    } else {
        format!("https://www.linguee.com/{source}-{target}/search?query={query}")
    };
    let html = live_get(&url)?;
    let class = if pons { "target" } else { "tag_trans" };
    html_class_text(&html, class).ok_or(Outcome::Fail)
}

fn sentence(text: &str) -> bool {
    text.chars().count() > 48 || text.contains(['\n', '。', '！', '？', '.', '!', '?'])
}

fn google_code(code: &str, allow_auto: bool) -> Result<String, Outcome> {
    let code = code.trim();
    if code.is_empty() || code.eq_ignore_ascii_case("auto") {
        return if allow_auto { Ok("auto".into()) } else { Err(Outcome::Fail) };
    }
    let lower = code.to_ascii_lowercase();
    let mapped = match lower.as_str() {
        "zh-cn" | "zh-hans" | "zh" | "zh-sg" => "zh-CN",
        "zh-tw" | "zh-hk" | "zh-hant" | "zh-mo" => "zh-TW",
        "en" | "en-us" | "en-gb" => "en",
        "ja" | "ja-jp" => "ja",
        "ko" | "ko-kr" => "ko",
        "fr" | "fr-fr" => "fr",
        "de" | "de-de" => "de",
        "es" | "es-es" => "es",
        "ru" | "ru-ru" => "ru",
        "pt" | "pt-br" | "pt-pt" => "pt",
        "it" | "it-it" => "it",
        other if is_tag(other) => other,
        _ => return Err(Outcome::Fail),
    };
    Ok(mapped.to_string())
}

fn memory_code(code: &str) -> Option<String> {
    match google_code(code, false) {
        Ok(value) if value != "auto" => Some(value),
        _ => None,
    }
}

/// MyMemory has no auto-detect. A Chinese sentence is treated as Chinese;
/// anything else as English. If that matches the target, the other one is used.
fn memory_source(source: &str, target: &str, text: &str) -> String {
    if let Some(code) = memory_code(source) {
        return code;
    }
    let target = memory_code(target).unwrap_or_else(|| "zh-CN".into());
    let guess = if text.chars().any(is_cjk) { "zh-CN" } else { "en" };
    if guess == target {
        if target == "en" { "zh-CN".into() } else { "en".into() }
    } else {
        guess.into()
    }
}

fn dict_name(code: &str, text: &str) -> Option<&'static str> {
    let owned;
    let code = if code.trim().is_empty() || code.eq_ignore_ascii_case("auto") {
        if text.chars().any(is_cjk) { "zh" } else { "en" }
    } else {
        owned = code.to_ascii_lowercase();
        match owned.as_str() {
            "zh-cn" | "zh-hans" | "zh" | "zh-sg" | "zh-tw" | "zh-hk" | "zh-hant" => "zh",
            "en" | "en-us" | "en-gb" => "en",
            "de" | "de-de" => "de",
            "fr" | "fr-fr" => "fr",
            "es" | "es-es" => "es",
            "it" | "it-it" => "it",
            "pt" | "pt-br" | "pt-pt" => "pt",
            "ru" | "ru-ru" => "ru",
            "pl" | "pl-pl" => "pl",
            "nl" | "nl-nl" => "nl",
            "sv" | "sv-se" => "sv",
            "el" => "el",
            other => other,
        }
    };
    Some(match code {
        "en" => "english",
        "de" => "german",
        "fr" => "french",
        "es" => "spanish",
        "it" => "italian",
        "pt" => "portuguese",
        "ru" => "russian",
        "pl" => "polish",
        "nl" => "dutch",
        "sv" => "swedish",
        "el" => "greek",
        "zh" => "chinese",
        _ => return None,
    })
}

fn is_cjk(ch: char) -> bool {
    ('\u{4e00}'..='\u{9fff}').contains(&ch)
}

fn is_tag(code: &str) -> bool {
    let mut parts = code.split('-');
    let language = parts.next().unwrap_or("");
    language.len() >= 2
        && language.len() <= 3
        && language.chars().all(|ch| ch.is_ascii_alphabetic())
        && parts.all(|part| !part.is_empty() && part.chars().all(|ch| ch.is_ascii_alphanumeric()))
}

fn parse_bing_token(body: &str) -> Result<String, Outcome> {
    let trimmed = body.trim().trim_matches('"');
    if trimmed.starts_with("ey") && !trimmed.contains(char::is_whitespace) {
        return Ok(trimmed.to_string());
    }
    if let Ok(value) = serde_json::from_str::<serde_json::Value>(body) {
        if let Some(token) = value.get("token").and_then(|item| item.as_str()) {
            let token = token.trim();
            if !token.is_empty() {
                return Ok(token.to_string());
            }
        }
    }
    if !trimmed.is_empty() && trimmed.len() < 4096 && !trimmed.contains('<') && !trimmed.contains(' ') {
        return Ok(trimmed.to_string());
    }
    Err(Outcome::Fail)
}

fn parse_google(body: &str) -> Result<String, String> {
    let value: serde_json::Value = serde_json::from_str(body).map_err(|_| "Google 返回的不是 JSON".to_string())?;
    let parts = value.get(0).and_then(|item| item.as_array()).ok_or("Google 没有译文")?;
    let mut out = String::new();
    for part in parts {
        if let Some(text) = part.get(0).and_then(|item| item.as_str()) {
            out.push_str(text);
        }
    }
    let out = out.trim();
    if out.is_empty() {
        Err("Google 没有译文".into())
    } else {
        Ok(out.to_string())
    }
}

fn parse_mymemory(body: &str) -> Result<String, String> {
    let value: serde_json::Value = serde_json::from_str(body).map_err(|_| "MyMemory 返回的不是 JSON".to_string())?;
    let status = value.pointer("/responseStatus").and_then(|item| item.as_i64()).unwrap_or(200);
    let text = value
        .pointer("/responseData/translatedText")
        .and_then(|item| item.as_str())
        .unwrap_or("")
        .trim();
    if status != 200 || text.is_empty() || text.contains("MYMEMORY WARNING") || text.contains("QUERY LENGTH") {
        return Err("MyMemory 没有译文".into());
    }
    Ok(text.to_string())
}

fn html_class_text(html: &str, class_name: &str) -> Option<String> {
    let mut rest = html;
    while let Some(pos) = rest.find("class=") {
        let after = &rest[pos + 6..];
        let mut chars = after.chars();
        let quote = chars.next()?;
        if quote != '"' && quote != '\'' {
            rest = chars.as_str();
            continue;
        }
        let after = &after[1..];
        let end = after.find(quote)?;
        let classes = &after[..end];
        let body = &after[end + 1..];
        rest = body;
        if !classes.split_whitespace().any(|class| class == class_name) {
            continue;
        }
        let gt = body.find('>')?;
        let inner = &body[gt + 1..];
        let end = inner.find("</").unwrap_or(inner.len().min(800));
        let text = squash(&decode_entities(&strip_tags(&inner[..end.min(800)])));
        if !text.is_empty() {
            return Some(text);
        }
    }
    None
}

fn strip_tags(input: &str) -> String {
    let mut out = String::new();
    let mut inside = false;
    for ch in input.chars() {
        match ch {
            '<' => inside = true,
            '>' => inside = false,
            _ if !inside => out.push(ch),
            _ => {}
        }
    }
    out
}

fn decode_entities(input: &str) -> String {
    let mut out = input.replace("&amp;", "&");
    out = out.replace("&nbsp;", " ");
    out = out.replace("&lt;", "<");
    out = out.replace("&gt;", ">");
    out = out.replace("&quot;", "\"");
    out = out.replace("&#39;", "'");
    out.replace("&apos;", "'")
}

fn squash(input: &str) -> String {
    input.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn encode(text: &str) -> String {
    let mut out = String::new();
    for byte in text.as_bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(*byte as char),
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

fn label(id: &str) -> String {
    ENGINES
        .iter()
        .find(|(key, _)| *key == id)
        .map(|(_, name)| (*name).to_string())
        .unwrap_or_else(|| id.to_string())
}

fn index_of(id: &str) -> usize {
    ENGINES.iter().position(|(key, _)| *key == id).unwrap_or(0)
}

fn current_order() -> Vec<&'static str> {
    let guard = ranks().lock().unwrap_or_else(|err| err.into_inner());
    sorted(&guard)
}

fn sorted(scores: &BTreeMap<String, u32>) -> Vec<&'static str> {
    let mut order: Vec<(usize, &'static str)> = ENGINES.iter().enumerate().map(|(index, (id, _))| (index, *id)).collect();
    order.sort_by_key(|(index, id)| (scores.get(*id).copied().unwrap_or(UNKNOWN + *index as u32), *index));
    order.into_iter().map(|(_, id)| id).collect()
}

fn record(id: &str, score: u32) {
    let saved = {
        let mut guard = ranks().lock().unwrap_or_else(|err| err.into_inner());
        guard.insert(id.to_string(), score);
        Saved { scores: guard.clone() }
    };
    if let Some(path) = FILE.get() {
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Ok(body) = serde_json::to_string(&saved) {
            let _ = std::fs::write(path, body);
        }
    }
}

fn ranks() -> &'static Mutex<BTreeMap<String, u32>> {
    RANKS.get_or_init(|| Mutex::new(read_scores()))
}

fn read_scores() -> BTreeMap<String, u32> {
    let Some(path) = FILE.get() else {
        return BTreeMap::new();
    };
    let Ok(body) = std::fs::read_to_string(path) else {
        return BTreeMap::new();
    };
    serde_json::from_str::<Saved>(&body).map(|saved| saved.scores).unwrap_or_default()
}

#[derive(Serialize, Deserialize, Default)]
struct Saved {
    scores: BTreeMap<String, u32>,
}

fn live_get(url: &str) -> Result<String, Outcome> {
    live(url, None, None)
}

fn live_post(url: &str, body: &str, bearer: Option<&str>) -> Result<String, Outcome> {
    live(url, Some(body), bearer)
}

#[cfg(test)]
fn live(_url: &str, _body: Option<&str>, _bearer: Option<&str>) -> Result<String, Outcome> {
    Err(Outcome::Fail)
}

#[cfg(not(test))]
fn live(url: &str, body: Option<&str>, bearer: Option<&str>) -> Result<String, Outcome> {
    let config = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(6)))
        .http_status_as_error(false)
        .build();
    let agent = ureq::Agent::new_with_config(config);
    let result = if let Some(body) = body {
        let mut request = agent
            .post(url)
            .header("Content-Type", "application/json")
            .header("User-Agent", USER_AGENT);
        if let Some(token) = bearer {
            request = request.header("Authorization", &format!("Bearer {token}"));
        }
        request.send(body.as_bytes())
    } else {
        agent.get(url).header("User-Agent", USER_AGENT).call()
    };
    let mut response = result.map_err(|_| Outcome::Fail)?;
    let status = response.status().as_u16();
    let raw = response
        .body_mut()
        .with_config()
        .limit(BODY_LIMIT)
        .read_to_string()
        .map_err(|_| Outcome::Fail)?;
    if !(200..300).contains(&status) || raw.trim().is_empty() {
        return Err(Outcome::Fail);
    }
    Ok(raw)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn measured_speed_sorts_first() {
        let mut scores = BTreeMap::new();
        scores.insert("mymemory".into(), 180);
        scores.insert("bing".into(), 900);
        let order = sorted(&scores);
        assert_eq!(order[0], "mymemory");
        assert_eq!(order[1], "bing");
    }

    #[test]
    fn failure_sorts_after_unknown() {
        let mut scores = BTreeMap::new();
        scores.insert("bing".into(), FAILED);
        let order = sorted(&scores);
        assert_eq!(order[0], "google");
        assert_eq!(*order.last().unwrap(), "bing");
    }

    #[test]
    fn default_order_is_the_basic_list() {
        assert_eq!(
            sorted(&BTreeMap::new()),
            ["bing", "google", "pons", "linguee", "mymemory"]
        );
    }

    #[test]
    fn google_joins_every_segment() {
        let text = parse_google(r#"[[["你好","hello",null,null,1],["世界","world"]],null,"en"]"#).unwrap();
        assert_eq!(text, "你好世界");
    }

    #[test]
    fn mymemory_rejects_its_own_warning() {
        let body = r#"{"responseStatus":200,"responseData":{"translatedText":"MYMEMORY WARNING: YOU USED ALL AVAILABLE FREE TRANSLATIONS"}}"#;
        assert!(parse_mymemory(body).is_err());
        let ok = r#"{"responseStatus":200,"responseData":{"translatedText":"你好"}}"#;
        assert_eq!(parse_mymemory(ok).unwrap(), "你好");
    }

    #[test]
    fn bing_token_is_the_raw_jwt() {
        assert_eq!(parse_bing_token("  eyJabc.def  ").unwrap(), "eyJabc.def");
        assert!(parse_bing_token("<html>no</html>").is_err());
    }

    #[test]
    fn dictionary_html_reads_the_class() {
        let html = r#"<div class="source">hello</div><div class="target"><a href="/x">你好 &amp; 世界</a></div>"#;
        assert_eq!(html_class_text(html, "target").as_deref(), Some("你好 & 世界"));
        let linguee = r#"<a class="tag_trans" href="/t">你好</a>"#;
        assert_eq!(html_class_text(linguee, "tag_trans").as_deref(), Some("你好"));
    }

    #[test]
    fn a_sentence_skips_the_dictionaries() {
        assert!(sentence("Hello, how are you?"));
        assert!(!sentence("hello"));
    }
}
