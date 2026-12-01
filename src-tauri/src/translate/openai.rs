//! OpenAI-compatible chat completions.
//!
//! The base URL is whatever the user saved (`https://api.deepseek.com/v1`,
//! `http://127.0.0.1:11434/v1`, …). This module appends `/chat/completions`
//! unless the URL already ends with that path.

use std::time::Duration;

use super::{EngineError, TranslateRequest};
use crate::config::EngineProfile;

const BODY_LIMIT: u64 = 256 * 1024;

pub struct OpenAiCompatible {
    base_url: String,
    api_key: String,
    model: String,
}

impl OpenAiCompatible {
    pub fn from_profile(profile: &EngineProfile) -> Result<Self, String> {
        let base_url = normalize_base_url(&profile.api_base_url)?;
        let api_key = profile.api_key.trim();
        if api_key.is_empty() || api_key.chars().any(char::is_whitespace) || api_key.len() > 512 {
            return Err("请填写 API 密钥".into());
        }
        let model = profile.model.trim();
        if model.is_empty() || model.chars().any(char::is_control) || model.len() > 128 {
            return Err("请填写模型名".into());
        }
        Ok(Self {
            base_url,
            api_key: api_key.to_string(),
            model: model.to_string(),
        })
    }
}

pub fn complete(
    profile: &EngineProfile,
    request: &TranslateRequest<'_>,
) -> Result<String, EngineError> {
    let engine = OpenAiCompatible::from_profile(profile).map_err(EngineError::Local)?;
    let headers = parse_extra_headers(&profile.extra_headers).map_err(EngineError::Local)?;
    let url = completions_url(&engine.base_url).map_err(EngineError::Local)?;
    let body = chat_body(&engine.model, request);
    let raw = post_chat(&url, &engine.api_key, &headers, &body).map_err(EngineError::Remote)?;
    parse_chat_response(&raw).map_err(EngineError::Remote)
}

pub fn normalize_base_url(raw: &str) -> Result<String, String> {
    let url = raw.trim().trim_end_matches('/');
    if url.is_empty() {
        return Err("请填写接口地址".into());
    }
    if url.len() > 200 {
        return Err("接口地址过长".into());
    }
    let lower = url.to_ascii_lowercase();
    if !(lower.starts_with("https://") || lower.starts_with("http://")) {
        return Err("接口地址需要以 http:// 或 https:// 开头".into());
    }
    if url.chars().any(char::is_whitespace) {
        return Err("接口地址里不能有空格".into());
    }
    Ok(url.to_string())
}

pub fn completions_url(base: &str) -> Result<String, String> {
    let base = normalize_base_url(base)?;
    if base.to_ascii_lowercase().ends_with("/chat/completions") {
        Ok(base)
    } else {
        Ok(format!("{base}/chat/completions"))
    }
}

pub fn parse_extra_headers(raw: &str) -> Result<Vec<(String, String)>, String> {
    let mut headers = Vec::new();
    for (index, line) in raw.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if headers.len() >= 8 {
            return Err("附加请求头最多 8 条".into());
        }
        let Some((name, value)) = line.split_once(':') else {
            return Err(format!("第 {} 行请求头需要是「名称: 值」", index + 1));
        };
        let name = name.trim();
        let value = value.trim();
        if name.is_empty()
            || name.len() > 64
            || value.len() > 512
            || !name.chars().all(|ch| ch.is_ascii_graphic() && ch != ':')
        {
            return Err("附加请求头无效".into());
        }
        if name.eq_ignore_ascii_case("authorization") {
            return Err("密钥请填在 API 密钥，不要写进请求头".into());
        }
        headers.push((name.to_string(), value.to_string()));
    }
    Ok(headers)
}

pub fn chat_body(model: &str, request: &TranslateRequest<'_>) -> serde_json::Value {
    serde_json::json!({
        "model": model,
        "temperature": 0.2,
        "messages": [
            {
                "role": "system",
                "content": system_prompt(request.source_lang, request.target_lang),
            },
            { "role": "user", "content": request.text }
        ]
    })
}

fn system_prompt(source: &str, target: &str) -> String {
    format!(
        "You translate text. Source language: {}. Target language: {}. Reply with only the translation. Do not add notes, quotes, or the original text.",
        language_name(source),
        language_name(target)
    )
}

pub(super) fn language_name(code: &str) -> &str {
    match code {
        "auto" => "detect it",
        "zh-CN" => "Simplified Chinese",
        "en" => "English",
        "ja" => "Japanese",
        other => other,
    }
}

pub fn parse_chat_response(body: &str) -> Result<String, String> {
    let value: serde_json::Value =
        serde_json::from_str(body).map_err(|_| "翻译接口返回的不是 JSON".to_string())?;
    if let Some(text) = text_at(&value, "/choices/0/message/content") {
        return Ok(text);
    }
    if let Some(text) = text_at(&value, "/choices/0/text") {
        return Ok(text);
    }
    if let Some(message) = error_text(&value) {
        return Err(scrub_public(&message));
    }
    Err("接口没有返回译文".into())
}

fn text_at(value: &serde_json::Value, pointer: &str) -> Option<String> {
    let text = value.pointer(pointer)?.as_str()?.trim();
    if text.is_empty() {
        None
    } else {
        Some(text.to_string())
    }
}

pub fn failure_message(status: u16, body: &str, secret: &str) -> String {
    let detail = serde_json::from_str::<serde_json::Value>(body)
        .ok()
        .as_ref()
        .and_then(error_text)
        .unwrap_or_default();
    let detail = truncate(&scrub(&detail, secret), 180);
    let head = match status {
        401 | 403 => "密钥被拒绝",
        404 => "找不到翻译接口，请确认地址以 /v1 结尾",
        429 => "接口限流，稍后再试",
        _ => "翻译接口返回了错误",
    };
    if detail.is_empty() {
        format!("{head}（HTTP {status}）")
    } else {
        format!("{head}（HTTP {status}）：{detail}")
    }
}

fn error_text(value: &serde_json::Value) -> Option<String> {
    let text = value
        .pointer("/error/message")
        .and_then(|item| item.as_str())
        .or_else(|| value.pointer("/message").and_then(|item| item.as_str()))?
        .trim();
    if text.is_empty() {
        None
    } else {
        Some(text.to_string())
    }
}

fn post_chat(
    url: &str,
    api_key: &str,
    headers: &[(String, String)],
    body: &serde_json::Value,
) -> Result<String, String> {
    let config = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(45)))
        .http_status_as_error(false)
        .build();
    let agent = ureq::Agent::new_with_config(config);
    let mut request = agent
        .post(url)
        .header("Authorization", format!("Bearer {api_key}"))
        .header("User-Agent", "Tip/0.1");
    for (name, value) in headers {
        request = request.header(name, value);
    }
    let mut response = request
        .send_json(body)
        .map_err(|err| transport_message(&err, api_key))?;
    let status = response.status().as_u16();
    let raw = response
        .body_mut()
        .with_config()
        .limit(BODY_LIMIT)
        .read_to_string()
        .map_err(|err| transport_message(&err, api_key))?;
    if !(200..300).contains(&status) {
        return Err(failure_message(status, &raw, api_key));
    }
    Ok(raw)
}

fn transport_message(err: &ureq::Error, secret: &str) -> String {
    let head = match err {
        ureq::Error::Timeout(_) => "翻译请求超时",
        ureq::Error::HostNotFound => "找不到翻译接口的主机",
        _ => "连不上翻译接口",
    };
    let detail = truncate(&scrub(&err.to_string(), secret), 160);
    if detail.is_empty() {
        head.to_string()
    } else {
        format!("{head}。{detail}")
    }
}

fn scrub(message: &str, secret: &str) -> String {
    let secret = secret.trim();
    if secret.len() < 4 {
        return message.to_string();
    }
    message.replace(secret, "•••")
}

fn scrub_public(message: &str) -> String {
    truncate(message, 180)
}

fn truncate(message: &str, max: usize) -> String {
    let message = message.trim();
    if message.chars().count() <= max {
        return message.to_string();
    }
    let cut: String = message.chars().take(max).collect();
    format!("{cut}…")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn completions_url_appends_the_chat_path() {
        assert_eq!(
            completions_url("https://api.deepseek.com/v1/").unwrap(),
            "https://api.deepseek.com/v1/chat/completions"
        );
        assert_eq!(
            completions_url("http://127.0.0.1:11434/v1").unwrap(),
            "http://127.0.0.1:11434/v1/chat/completions"
        );
        assert_eq!(
            completions_url("https://example.com/v1/chat/completions").unwrap(),
            "https://example.com/v1/chat/completions"
        );
    }

    #[test]
    fn completions_url_rejects_a_bare_host() {
        assert!(completions_url("api.deepseek.com").is_err());
        assert!(completions_url("").is_err());
    }

    #[test]
    fn chat_body_sends_the_model_and_not_a_key() {
        let request = TranslateRequest {
            text: "good morning",
            source_lang: "en",
            target_lang: "zh-CN",
        };
        let body = chat_body("deepseek-chat", &request);
        assert_eq!(body["model"], "deepseek-chat");
        let raw = body.to_string();
        assert!(raw.contains("good morning"));
        assert!(raw.contains("Simplified Chinese"));
        assert!(!raw.to_lowercase().contains("bearer"));
        assert!(!raw.contains("api_key"));
    }

    #[test]
    fn parser_returns_only_the_translation() {
        let body = r#"{"choices":[{"message":{"content":"  早安  ","role":"assistant"}}]}"#;
        assert_eq!(parse_chat_response(body).unwrap(), "早安");
    }

    #[test]
    fn parser_rejects_an_empty_choice() {
        let err = parse_chat_response(r#"{"choices":[{"message":{"content":"  "}}]}"#).unwrap_err();
        assert!(!err.contains("choices"));
        assert_eq!(err, "接口没有返回译文");
    }

    #[test]
    fn failure_message_strips_the_key() {
        let secret = "sk-test-secret";
        let body = format!(r#"{{"error":{{"message":"rejected {secret}"}}}}"#);
        let message = failure_message(401, &body, secret);
        assert!(message.contains("密钥被拒绝"));
        assert!(!message.contains(secret));
        assert!(message.contains("•••"));
    }
}
