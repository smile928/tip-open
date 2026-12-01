//! Azure AI Translator v3.
//!
//! A saved key calls `api.cognitive.microsofttranslator.com` with
//! `Ocp-Apim-Subscription-Key`. An empty key is a local error: Tip does not
//! call Bing's web translator. Request failures are remote errors so the
//! backup engine can run once.

use std::time::Duration;

use super::{EngineError, TranslateRequest};
use crate::config::EngineProfile;

const TRANSLATE_URL: &str = "https://api.cognitive.microsofttranslator.com/translate";
const BODY_LIMIT: u64 = 256 * 1024;
const MISSING_KEY: &str = "请填写微软翻译的密钥";

pub fn translate(
    profile: &EngineProfile,
    request: &TranslateRequest<'_>,
) -> Result<String, EngineError> {
    let call = build_call(profile, request).map_err(EngineError::Local)?;
    perform(&call, request.text).map_err(EngineError::Remote)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TranslateCall {
    pub url: String,
    pub body: String,
    pub key: String,
    pub region: Option<String>,
}

pub fn build_call(
    profile: &EngineProfile,
    request: &TranslateRequest<'_>,
) -> Result<TranslateCall, String> {
    let key = profile.api_key.trim();
    if key.is_empty() {
        return Err(MISSING_KEY.into());
    }
    if key.chars().any(char::is_whitespace) || key.len() > 512 {
        return Err("密钥格式不正确".into());
    }
    let region = profile.region.trim();
    let region = if region.is_empty() {
        None
    } else if !is_region(region) {
        return Err("区域只能包含字母、数字和连字符".into());
    } else {
        Some(region.to_string())
    };
    Ok(TranslateCall {
        url: translate_url(request.source_lang, request.target_lang)?,
        body: translate_body(request.text),
        key: key.to_string(),
        region,
    })
}

pub fn translate_url(source: &str, target: &str) -> Result<String, String> {
    let to = map_language(target)?.ok_or_else(|| "请先在基础设置里选择目标语言".to_string())?;
    let mut url = format!("{TRANSLATE_URL}?api-version=3.0&to={to}");
    if let Some(from) = map_language(source)? {
        url.push_str("&from=");
        url.push_str(&from);
    }
    Ok(url)
}

pub fn translate_body(text: &str) -> String {
    serde_json::json!([{ "Text": text }]).to_string()
}

/// `None` means omit `from` (auto-detect).
pub fn map_language(code: &str) -> Result<Option<String>, String> {
    let code = code.trim();
    if code.is_empty() || code.eq_ignore_ascii_case("auto") {
        return Ok(None);
    }
    let mapped = match code.to_ascii_lowercase().as_str() {
        "zh-cn" | "zh-hans" | "zh" | "zh-sg" => "zh-Hans",
        "zh-tw" | "zh-hk" | "zh-hant" | "zh-mo" => "zh-Hant",
        "en" | "en-us" | "en-gb" => "en",
        "ja" | "ja-jp" => "ja",
        "ko" | "ko-kr" => "ko",
        "fr" | "fr-fr" => "fr",
        "de" | "de-de" => "de",
        "es" | "es-es" => "es",
        "ru" | "ru-ru" => "ru",
        "pt" | "pt-br" | "pt-pt" => "pt",
        "it" | "it-it" => "it",
        "vi" => "vi",
        "th" => "th",
        "id" => "id",
        "ar" => "ar",
        "nl" => "nl",
        "pl" => "pl",
        "tr" => "tr",
        "uk" => "uk",
        _ => "",
    };
    if !mapped.is_empty() {
        return Ok(Some(mapped.to_string()));
    }
    if is_language_tag(code) {
        return Ok(Some(code.to_string()));
    }
    Err(format!("不认识的语言代码「{code}」"))
}

pub fn parse_translate_response(body: &str) -> Result<String, String> {
    let value: serde_json::Value =
        serde_json::from_str(body).map_err(|_| "微软翻译返回的不是 JSON".to_string())?;
    let text = value
        .pointer("/0/translations/0/text")
        .and_then(|item| item.as_str())
        .map(str::trim)
        .filter(|text| !text.is_empty());
    match text {
        Some(text) => Ok(text.to_string()),
        None => Err("微软翻译没有返回译文".into()),
    }
}

pub fn format_error(status: u16, body: &str, secret: &str, source: &str) -> String {
    let value = serde_json::from_str::<serde_json::Value>(body).ok();
    let code = value
        .as_ref()
        .and_then(|item| item.pointer("/error/code"))
        .map(|item| match item.as_str() {
            Some(text) => text.to_string(),
            None => item.to_string().trim_matches('"').to_string(),
        })
        .unwrap_or_default();
    let message = value
        .as_ref()
        .and_then(|item| item.pointer("/error/message"))
        .and_then(|item| item.as_str())
        .unwrap_or("")
        .trim();
    let message = scrub(message, &[secret, source]);
    let head = match code.as_str() {
        "401000" | "401001" | "401002" => "密钥无效或未授权",
        "403000" | "403001" => "没有权限，请检查密钥和区域",
        "429000" | "429001" | "429002" => "请求过于频繁，稍后再试",
        "400036" | "400050" | "400072" => "语言或请求参数不正确",
        _ if status == 401 || status == 403 => "密钥无效或未授权",
        _ if status == 429 => "请求过于频繁，稍后再试",
        _ => "微软翻译请求失败",
    };
    let code = if code.is_empty() {
        format!("HTTP {status}")
    } else {
        code
    };
    if message.is_empty() {
        format!("{head}（{code}）")
    } else {
        format!("{head}（{code}）：{message}")
    }
}

fn perform(call: &TranslateCall, source: &str) -> Result<String, String> {
    let config = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(20)))
        .http_status_as_error(false)
        .build();
    let agent = ureq::Agent::new_with_config(config);
    let mut request = agent
        .post(&call.url)
        .header("Content-Type", "application/json")
        .header("User-Agent", "Tip/0.1")
        .header("Ocp-Apim-Subscription-Key", &call.key);
    if let Some(region) = &call.region {
        request = request.header("Ocp-Apim-Subscription-Region", region);
    }
    let mut response = request
        .send(call.body.as_bytes())
        .map_err(|err| transport_message(&err, &call.key, source))?;
    let status = response.status().as_u16();
    let raw = response
        .body_mut()
        .with_config()
        .limit(BODY_LIMIT)
        .read_to_string()
        .map_err(|err| transport_message(&err, &call.key, source))?;
    if !(200..300).contains(&status) {
        return Err(format_error(status, &raw, &call.key, source));
    }
    parse_translate_response(&raw).map_err(|err| scrub(&err, &[&call.key, source]))
}

fn transport_message(err: &ureq::Error, secret: &str, source: &str) -> String {
    let head = match err {
        ureq::Error::Timeout(_) => "微软翻译请求超时",
        ureq::Error::HostNotFound => "找不到微软翻译的主机",
        _ => "连不上微软翻译",
    };
    let detail = scrub(&err.to_string(), &[secret, source]);
    let detail = truncate(&detail, 160);
    if detail.is_empty() {
        head.to_string()
    } else {
        format!("{head}。{detail}")
    }
}

fn scrub(message: &str, secrets: &[&str]) -> String {
    let mut message = message.to_string();
    for secret in secrets {
        let secret = secret.trim();
        if secret.len() >= 4 {
            message = message.replace(secret, "•••");
        }
    }
    truncate(&message, 180)
}

fn truncate(message: &str, max: usize) -> String {
    let message = message.trim();
    if message.chars().count() <= max {
        return message.to_string();
    }
    let cut: String = message.chars().take(max).collect();
    format!("{cut}…")
}

fn is_region(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 64
        && value
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '-')
}

fn is_language_tag(value: &str) -> bool {
    let mut parts = value.split('-');
    let Some(first) = parts.next() else {
        return false;
    };
    if !(2..=3).contains(&first.len()) || !first.chars().all(|ch| ch.is_ascii_alphabetic()) {
        return false;
    }
    parts.all(|part| {
        (2..=8).contains(&part.len()) && part.chars().all(|ch| ch.is_ascii_alphanumeric())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request<'a>(source: &'a str, target: &'a str) -> TranslateRequest<'a> {
        TranslateRequest {
            text: "Hello, world",
            source_lang: source,
            target_lang: target,
        }
    }

    fn profile(key: &str, region: &str) -> EngineProfile {
        let mut profile = EngineProfile::default();
        profile.id = "ms".into();
        profile.name = "微软".into();
        profile.provider = "microsoft".into();
        profile.api_key = key.into();
        profile.region = region.into();
        profile
    }

    #[test]
    fn maps_tip_codes_and_omits_auto() {
        assert_eq!(map_language("auto").unwrap(), None);
        assert_eq!(map_language("zh-CN").unwrap().as_deref(), Some("zh-Hans"));
        assert_eq!(map_language("zh-TW").unwrap().as_deref(), Some("zh-Hant"));
        assert_eq!(map_language("en").unwrap().as_deref(), Some("en"));
        assert_eq!(map_language("ja").unwrap().as_deref(), Some("ja"));
        assert_eq!(map_language("ko").unwrap().as_deref(), Some("ko"));
        assert_eq!(map_language("fr").unwrap().as_deref(), Some("fr"));
        assert_eq!(map_language("de").unwrap().as_deref(), Some("de"));
        assert_eq!(map_language("es").unwrap().as_deref(), Some("es"));
        assert_eq!(map_language("ru").unwrap().as_deref(), Some("ru"));
        assert_eq!(map_language("pt-BR").unwrap().as_deref(), Some("pt"));
    }

    #[test]
    fn url_uses_target_and_skips_auto_source() {
        let url = translate_url("auto", "zh-CN").unwrap();
        assert!(url.starts_with(
            "https://api.cognitive.microsofttranslator.com/translate?api-version=3.0&to=zh-Hans"
        ));
        assert!(!url.contains("from="));
        let url = translate_url("en", "ja").unwrap();
        assert!(url.contains("to=ja"));
        assert!(url.contains("from=en"));
    }

    #[test]
    fn body_is_the_text_array_and_not_the_key() {
        let call = build_call(
            &profile("secret-key-value", "eastasia"),
            &request("en", "zh-CN"),
        )
        .unwrap();
        assert_eq!(call.body, r#"[{"Text":"Hello, world"}]"#);
        assert!(!call.body.contains("secret-key-value"));
        assert!(!call.url.contains("secret-key-value"));
        assert_eq!(call.key, "secret-key-value");
        assert_eq!(call.region.as_deref(), Some("eastasia"));
    }

    #[test]
    fn empty_key_is_a_prompt_and_does_not_call_out() {
        let err = translate(&profile("", ""), &request("auto", "zh-CN")).unwrap_err();
        assert!(matches!(err, EngineError::Local(_)));
        assert!(err.message().contains("密钥"));
        assert!(!err.message().to_ascii_lowercase().contains("bing"));
    }

    #[test]
    fn parser_reads_translation() {
        let body = r#"[{"detectedLanguage":{"language":"en","score":1.0},"translations":[{"text":"你好，世界","to":"zh-Hans"}]}]"#;
        assert_eq!(parse_translate_response(body).unwrap(), "你好，世界");
    }

    #[test]
    fn error_json_is_chinese_and_hides_the_key() {
        let secret = "ms-live-key";
        let body = format!(
            r#"{{"error":{{"code":401000,"message":"rejected {secret} for Hello, world"}}}}"#
        );
        let message = format_error(401, &body, secret, "Hello, world");
        assert!(message.contains("密钥无效或未授权"));
        assert!(message.contains("401000"));
        assert!(!message.contains(secret));
        assert!(!message.contains("Hello, world"));
    }
}
