//! Translation engines.
//!
//! A selection does not call an engine. The translate command runs only when
//! the panel asks. It tries the primary profile, then the backup once if the
//! request itself fails.

pub mod cloud;
pub mod local_free;
mod machine;
mod microsoft;
mod openai;
mod registry;

use serde::Serialize;

pub use openai::{normalize_base_url as openai_base_url, parse_extra_headers};
pub use registry::validate_profile;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TranslateRequest<'a> {
    pub text: &'a str,
    pub source_lang: &'a str,
    pub target_lang: &'a str,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TranslateResponse {
    pub text: String,
    pub engine_id: String,
    pub profile_name: String,
    pub used_backup: bool,
}

#[derive(Debug)]
pub enum EngineError {
    /// Missing fields or a bad setting. Do not try the backup.
    Local(String),
    /// The request was attempted and failed. The backup may run once.
    Remote(String),
}

impl EngineError {
    fn message(&self) -> &str {
        match self {
            Self::Local(message) | Self::Remote(message) => message,
        }
    }
}

pub trait Translator: Send + Sync {
    fn id(&self) -> &'static str;
    fn translate(&self, request: &TranslateRequest<'_>) -> Result<TranslateResponse, String>;
}

/// No endpoint, no key, no invented translation.
pub struct UnconfiguredTranslator;

impl Translator for UnconfiguredTranslator {
    fn id(&self) -> &'static str {
        "unconfigured"
    }

    fn translate(&self, request: &TranslateRequest<'_>) -> Result<TranslateResponse, String> {
        let _ = request;
        Err("no translation engine is configured".into())
    }
}

/// Live output for the panel. `Start` opens each engine attempt, so text
/// from a primary that failed half-way is dropped before the backup writes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum StreamEvent {
    Start,
    Delta { text: String },
}

pub fn translate_with(
    config: &crate::config::AppConfig,
    text: &str,
) -> Result<TranslateResponse, String> {
    translate_streaming(config, text, &|_| {})
}

/// Like [`translate_with`], reporting partial output to `sink` from engines
/// that stream (today `tip_cloud`). The result is still the whole text.
pub fn translate_streaming(
    config: &crate::config::AppConfig,
    text: &str,
    sink: &dyn Fn(StreamEvent),
) -> Result<TranslateResponse, String> {
    let text = text.trim();
    if text.is_empty() {
        return Err("没有可翻译的文字".into());
    }
    let request = TranslateRequest {
        text,
        source_lang: config.source_language.trim(),
        target_lang: config.target_language.trim(),
    };
    // No custom engine: the basic tier calls the free interfaces from this computer.
    let Some(primary) = config.profile(&config.primary_profile_id) else {
        sink(StreamEvent::Start);
        return local_free::translate(&request);
    };
    let backup = config.profile(&config.backup_profile_id);
    translate_chain(primary, backup, &request, |profile, request| {
        sink(StreamEvent::Start);
        run_provider_streaming(profile, request, &|text| {
            sink(StreamEvent::Delta { text: text.to_string() })
        })
    })
}

fn run_provider_streaming(
    profile: &crate::config::EngineProfile,
    request: &TranslateRequest<'_>,
    on_delta: &dyn Fn(&str),
) -> Result<String, EngineError> {
    match profile.provider.trim() {
        "tip_cloud" => cloud::translate_stream(request, on_delta),
        _ => run_provider(profile, request),
    }
}

pub fn run_provider(
    profile: &crate::config::EngineProfile,
    request: &TranslateRequest<'_>,
) -> Result<String, EngineError> {
    match profile.provider.trim() {
        "openai_compatible" => openai::complete(profile, request),
        "tip_cloud" => cloud::translate(request),
        "baidu" | "tencent" | "microsoft" | "deepl" => machine::attempt(profile, request),
        _ => Err(EngineError::Local("未知的翻译服务".into())),
    }
}

pub fn translate_chain(
    primary: &crate::config::EngineProfile,
    backup: Option<&crate::config::EngineProfile>,
    request: &TranslateRequest<'_>,
    mut call: impl FnMut(
        &crate::config::EngineProfile,
        &TranslateRequest<'_>,
    ) -> Result<String, EngineError>,
) -> Result<TranslateResponse, String> {
    match call(primary, request) {
        Ok(text) => Ok(response(primary, text, false)),
        Err(EngineError::Local(err)) => Err(format!("主引擎「{}」：{err}", primary.name.trim())),
        Err(EngineError::Remote(err)) => {
            let Some(backup) = backup.filter(|item| item.id != primary.id) else {
                return Err(format!("主引擎「{}」失败：{err}", primary.name.trim()));
            };
            match call(backup, request) {
                Ok(text) => Ok(response(backup, text, true)),
                Err(failure) => Err(format!(
                    "主引擎「{}」失败：{err}。备用引擎「{}」也失败：{}",
                    primary.name.trim(),
                    backup.name.trim(),
                    failure.message()
                )),
            }
        }
    }
}

fn response(
    profile: &crate::config::EngineProfile,
    text: String,
    used_backup: bool,
) -> TranslateResponse {
    TranslateResponse {
        text,
        engine_id: profile.provider.trim().to_string(),
        profile_name: profile.name.trim().to_string(),
        used_backup,
    }
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TestProfileResult {
    pub text: String,
}

/// Translate a fixed sentence with this profile only. No backup.
///
/// Requests block on the network. Commands that are not `async` run on the
/// main thread, which froze every window until the engine answered.
#[tauri::command]
pub async fn test_profile(
    profile: crate::config::EngineProfile,
    source_language: String,
    target_language: String,
) -> Result<TestProfileResult, String> {
    tauri::async_runtime::spawn_blocking(move || {
        test_profile_blocking(profile, source_language, target_language)
    })
    .await
    .map_err(|err| err.to_string())?
}

fn test_profile_blocking(
    profile: crate::config::EngineProfile,
    source_language: String,
    target_language: String,
) -> Result<TestProfileResult, String> {
    eprintln!("[tip] test profile provider={}", profile.provider.trim());
    let request = TranslateRequest {
        text: "Hello, world",
        source_lang: source_language.trim(),
        target_lang: target_language.trim(),
    };
    match run_provider(&profile, &request) {
        Ok(text) => Ok(TestProfileResult { text }),
        Err(err) => Err(err.message().to_string()),
    }
}

#[tauri::command]
pub async fn translate_text(
    app: tauri::AppHandle,
    text: String,
    on_event: tauri::ipc::Channel<StreamEvent>,
) -> Result<TranslateResponse, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let config = crate::config::load_config(app)?;
        let chars = text.trim().chars().count();
        eprintln!(
            "[tip] translate primary={} backup={} chars={chars}",
            config.primary_profile_id, config.backup_profile_id
        );
        translate_streaming(&config, &text, &|event| {
            let _ = on_event.send(event);
        })
    })
    .await
    .map_err(|err| err.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{AppConfig, EngineProfile};

    fn profile(id: &str, provider: &str) -> EngineProfile {
        let mut profile = EngineProfile::default();
        profile.id = id.into();
        profile.name = id.into();
        profile.provider = provider.into();
        profile
    }

    fn request() -> TranslateRequest<'static> {
        TranslateRequest {
            text: "secret sentence from the page",
            source_lang: "en",
            target_lang: "zh-CN",
        }
    }

    #[test]
    fn unconfigured_engine_does_not_echo_source() {
        let engine = UnconfiguredTranslator;
        let err = engine.translate(&request()).unwrap_err();
        assert!(!err.contains("secret"));
        assert_eq!(engine.id(), "unconfigured");
    }

    #[test]
    fn missing_primary_uses_local_free_and_stays_quiet() {
        let err =
            translate_with(&AppConfig::default(), "secret sentence from the page").unwrap_err();
        assert!(!err.contains("secret"));
        assert!(err.contains("基础翻译"));
    }

    #[test]
    fn empty_text_is_a_miss() {
        let err = translate_with(&AppConfig::default(), "   ").unwrap_err();
        assert_eq!(err, "没有可翻译的文字");
    }

    #[test]
    fn local_failure_does_not_call_backup() {
        let primary = profile("main", "openai_compatible");
        let backup = profile("spare", "deepl");
        let mut calls = Vec::new();
        let err = translate_chain(&primary, Some(&backup), &request(), |item, _| {
            calls.push(item.id.clone());
            Err(EngineError::Local("请填写 API 密钥".into()))
        })
        .unwrap_err();
        assert_eq!(calls, ["main"]);
        assert!(err.contains("密钥"));
        assert!(!err.contains("secret sentence"));
        assert!(!err.contains("spare"));
    }

    #[test]
    fn remote_failure_uses_backup_once() {
        let primary = profile("main", "baidu");
        let backup = profile("spare", "openai_compatible");
        let mut calls = Vec::new();
        let result = translate_chain(&primary, Some(&backup), &request(), |item, _| {
            calls.push(item.id.clone());
            if item.id == "main" {
                Err(EngineError::Remote("连不上翻译接口".into()))
            } else {
                Ok("译文".into())
            }
        })
        .unwrap();
        assert_eq!(calls, ["main", "spare"]);
        assert!(result.used_backup);
        assert_eq!(result.profile_name, "spare");
        assert_eq!(result.text, "译文");
    }

    #[test]
    fn backup_failure_stops() {
        let primary = profile("main", "baidu");
        let backup = profile("spare", "deepl");
        let mut calls = 0;
        let err = translate_chain(&primary, Some(&backup), &request(), |_, _| {
            calls += 1;
            Err(EngineError::Remote("down".into()))
        })
        .unwrap_err();
        assert_eq!(calls, 2);
        assert!(err.contains("备用引擎"));
        assert!(!err.contains("secret sentence"));
    }

    #[test]
    fn stream_events_serialize_for_the_panel() {
        assert_eq!(serde_json::to_string(&StreamEvent::Start).unwrap(), r#"{"kind":"start"}"#);
        assert_eq!(
            serde_json::to_string(&StreamEvent::Delta { text: "你".into() }).unwrap(),
            r#"{"kind":"delta","text":"你"}"#
        );
    }

    #[test]
    fn each_attempt_starts_a_fresh_stream() {
        let mut config = AppConfig::default();
        let mut primary = profile("main", "tip_cloud");
        primary.name = "内置".into();
        let mut backup = profile("spare", "openai_compatible");
        backup.api_base_url = "https://api.deepseek.com/v1".into();
        backup.model = "deepseek-chat".into();
        config.profiles = vec![primary, backup];
        config.primary_profile_id = "main".into();
        config.backup_profile_id = "spare".into();
        let events = std::cell::RefCell::new(Vec::new());
        // Not signed in: a local miss, so only one attempt and one Start.
        let err = translate_streaming(&config, "hello", &|event| events.borrow_mut().push(event))
            .unwrap_err();
        assert!(err.contains("登录"));
        assert_eq!(events.into_inner(), [StreamEvent::Start]);
    }

    #[test]
    fn filled_machine_profile_is_a_remote_stub() {
        let mut profile = profile("baidu-1", "baidu");
        profile.app_id = "123".into();
        profile.api_key = "baidu-key".into();
        let err = run_provider(&profile, &request()).unwrap_err();
        assert!(matches!(err, EngineError::Remote(_)));
        assert!(err.message().contains("百度翻译"));
        assert!(!err.message().contains("secret sentence"));
        assert!(!err.message().contains("baidu-key"));
    }

    #[test]
    fn openai_profile_missing_key_does_not_call_out() {
        let mut config = AppConfig::default();
        let mut profile = profile("ai", "openai_compatible");
        profile.api_base_url = "https://api.deepseek.com/v1".into();
        profile.model = "deepseek-chat".into();
        config.profiles = vec![profile];
        config.primary_profile_id = "ai".into();
        let err = translate_with(&config, "please translate this").unwrap_err();
        assert!(err.contains("密钥"));
        assert!(!err.contains("please translate"));
    }
}
