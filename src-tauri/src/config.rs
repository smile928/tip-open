//! JSON config under the OS app-config directory (`config.json`).
//!
//! Keys stay in this local file. A translation request sends a key only to
//! that profile's endpoint, when the panel translates.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct EngineProfile {
    pub id: String,
    pub name: String,
    pub provider: String,
    pub api_key: String,
    pub secret: String,
    pub app_id: String,
    pub region: String,
    pub api_base_url: String,
    pub model: String,
    pub extra_headers: String,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AppConfig {
    pub version: u32,
    pub hotkey: String,
    pub source_language: String,
    pub target_language: String,
    pub profiles: Vec<EngineProfile>,
    pub primary_profile_id: String,
    pub backup_profile_id: String,
    /// Hotkey captures translate immediately. Missing JSON means on.
    pub auto_translate_on_selection: bool,
    pub screenshot_hotkey: String,
    /// In-place overlay translation. Missing JSON migrates to the platform default.
    pub inplace_hotkey: String,
    pub ocr_copy_hotkey: String,
    /// Opens an empty panel. Missing JSON stays unbound.
    pub type_hotkey: String,
    /// Opens settings. Missing JSON stays unbound.
    pub settings_hotkey: String,
    /// Screenshot editor. Missing JSON migrates to the platform default.
    pub annotate_hotkey: String,
    /// 录屏. Missing JSON migrates to the platform default.
    pub record_hotkey: String,
    /// 便签: a new sticky note. Missing JSON migrates to the platform default.
    pub note_hotkey: String,
    /// 屏幕画板: toggles drawing on the live desktop.
    pub board_hotkey: String,
    /// 待办: toggles the to-do panel. Missing JSON stays unbound.
    pub todo_hotkey: String,
    /// 超级快捷键: opens the radial menu at the cursor. Missing JSON migrates to the platform default (Cmd+Click on macOS).
    pub radial_hotkey: String,
    /// Last folder used by 截图 → 保存. Empty means Pictures\\Tip.
    pub annotate_save_dir: String,
    /// `auto`, `zh-Hans`, `zh-Hant`, or `en`.
    pub ocr_language: String,
    /// Also copy recognized text when screenshot translation opens the panel.
    pub ocr_auto_copy: bool,
    /// `paddle` or `system`.
    pub ocr_engine: String,
    /// Always `auto` (see `dock`); 设置 no longer offers a choice.
    pub tray_icon_style: String,
    /// `dark` or `light`. Missing JSON means dark, matching the icon.
    pub theme: String,
    /// 录屏 output size by the short side: `source`, `1440`, `1080`, or `720`.
    pub record_resolution: String,
    /// `high`, `medium`, or `low` (bitrate).
    pub record_quality: String,
    /// 24, 30, or 60.
    pub record_fps: u32,
    /// Fetch a new version's installer while the computer is idle. Missing JSON means on.
    pub auto_download_update: bool,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            version: 2,
            hotkey: crate::hotkey::live_hotkey_label().to_string(),
            source_language: "auto".to_string(),
            target_language: "zh-CN".to_string(),
            profiles: Vec::new(),
            primary_profile_id: String::new(),
            backup_profile_id: String::new(),
            auto_translate_on_selection: true,
            screenshot_hotkey: crate::hotkey::default_screenshot_hotkey().to_string(),
            inplace_hotkey: crate::hotkey::default_inplace_hotkey().to_string(),
            ocr_copy_hotkey: crate::hotkey::default_ocr_copy_hotkey().to_string(),
            type_hotkey: String::new(),
            settings_hotkey: String::new(),
            annotate_hotkey: crate::hotkey::default_annotate_hotkey().to_string(),
            record_hotkey: crate::hotkey::default_record_hotkey().to_string(),
            note_hotkey: crate::hotkey::default_note_hotkey().to_string(),
            board_hotkey: crate::hotkey::default_board_hotkey().to_string(),
            todo_hotkey: String::new(),
            radial_hotkey: crate::hotkey::default_radial_hotkey().to_string(),
            annotate_save_dir: String::new(),
            ocr_language: "auto".to_string(),
            ocr_auto_copy: false,
            ocr_engine: crate::ocr::default_engine().to_string(),
            tray_icon_style: "auto".to_string(),
            theme: "dark".to_string(),
            record_resolution: "1080".to_string(),
            record_quality: "medium".to_string(),
            record_fps: 60,
            auto_download_update: true,
        }
    }
}

impl AppConfig {
    pub fn profile(&self, id: &str) -> Option<&EngineProfile> {
        let id = id.trim();
        if id.is_empty() {
            return None;
        }
        self.profiles.iter().find(|profile| profile.id == id)
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct StoredConfig {
    version: u32,
    hotkey: Option<String>,
    source_language: String,
    target_language: String,
    profiles: Vec<EngineProfile>,
    primary_profile_id: String,
    backup_profile_id: String,
    /// `None` when an older file omitted the switch. That migrates to on.
    auto_translate_on_selection: Option<bool>,
    screenshot_hotkey: Option<String>,
    inplace_hotkey: Option<String>,
    ocr_copy_hotkey: Option<String>,
    type_hotkey: Option<String>,
    settings_hotkey: Option<String>,
    annotate_hotkey: Option<String>,
    record_hotkey: Option<String>,
    note_hotkey: Option<String>,
    board_hotkey: Option<String>,
    todo_hotkey: Option<String>,
    radial_hotkey: Option<String>,
    annotate_save_dir: String,
    ocr_language: String,
    ocr_auto_copy: bool,
    ocr_engine: String,
    tray_icon_style: String,
    theme: String,
    record_resolution: String,
    record_quality: String,
    record_fps: u32,
    auto_download_update: Option<bool>,
    engine: String,
    api_base_url: String,
    api_key: String,
    model: String,
}

impl Default for StoredConfig {
    fn default() -> Self {
        Self {
            version: 0,
            hotkey: None,
            source_language: String::new(),
            target_language: String::new(),
            profiles: Vec::new(),
            primary_profile_id: String::new(),
            backup_profile_id: String::new(),
            auto_translate_on_selection: None,
            screenshot_hotkey: None,
            inplace_hotkey: None,
            ocr_copy_hotkey: None,
            type_hotkey: None,
            settings_hotkey: None,
            annotate_hotkey: None,
            record_hotkey: None,
            note_hotkey: None,
            board_hotkey: None,
            todo_hotkey: None,
            radial_hotkey: None,
            annotate_save_dir: String::new(),
            ocr_language: String::new(),
            ocr_auto_copy: false,
            ocr_engine: String::new(),
            tray_icon_style: String::new(),
            theme: String::new(),
            record_resolution: String::new(),
            record_quality: String::new(),
            record_fps: 0,
            auto_download_update: None,
            engine: String::new(),
            api_base_url: String::new(),
            api_key: String::new(),
            model: String::new(),
        }
    }
}

impl StoredConfig {
    fn into_config(self) -> AppConfig {
        let mut config = AppConfig {
            version: self.version,
            hotkey: migrate_hotkey(self.hotkey, crate::hotkey::default_selection_hotkey()),
            source_language: self.source_language,
            target_language: self.target_language,
            profiles: self.profiles,
            primary_profile_id: self.primary_profile_id,
            backup_profile_id: self.backup_profile_id,
            auto_translate_on_selection: self.auto_translate_on_selection.unwrap_or(true),
            screenshot_hotkey: migrate_hotkey(
                self.screenshot_hotkey,
                crate::hotkey::default_screenshot_hotkey(),
            ),
            inplace_hotkey: migrate_hotkey(
                self.inplace_hotkey,
                crate::hotkey::default_inplace_hotkey(),
            ),
            ocr_copy_hotkey: migrate_hotkey(
                self.ocr_copy_hotkey,
                crate::hotkey::default_ocr_copy_hotkey(),
            ),
            type_hotkey: migrate_hotkey(self.type_hotkey, ""),
            settings_hotkey: migrate_hotkey(self.settings_hotkey, ""),
            annotate_hotkey: migrate_hotkey(
                self.annotate_hotkey,
                crate::hotkey::default_annotate_hotkey(),
            ),
            record_hotkey: migrate_hotkey(self.record_hotkey, crate::hotkey::default_record_hotkey()),
            note_hotkey: migrate_hotkey(self.note_hotkey, crate::hotkey::default_note_hotkey()),
            board_hotkey: migrate_hotkey(self.board_hotkey, crate::hotkey::default_board_hotkey()),
            todo_hotkey: migrate_hotkey(self.todo_hotkey, ""),
            radial_hotkey: migrate_hotkey(self.radial_hotkey, crate::hotkey::default_radial_hotkey()),
            annotate_save_dir: self.annotate_save_dir.trim().to_string(),
            ocr_language: self.ocr_language,
            ocr_auto_copy: self.ocr_auto_copy,
            ocr_engine: self.ocr_engine,
            tray_icon_style: self.tray_icon_style,
            theme: self.theme,
            record_resolution: self.record_resolution,
            record_quality: self.record_quality,
            record_fps: self.record_fps,
            auto_download_update: self.auto_download_update.unwrap_or(true),
        };
        let legacy = self.engine == "openai_compatible"
            || !self.api_base_url.trim().is_empty()
            || !self.api_key.trim().is_empty()
            || !self.model.trim().is_empty();
        if config.profiles.is_empty() && legacy {
            config.profiles.push(EngineProfile {
                id: "migrated-openai".into(),
                name: "OpenAI 兼容".into(),
                provider: "openai_compatible".into(),
                api_key: self.api_key,
                api_base_url: self.api_base_url,
                model: self.model,
                ..EngineProfile::default()
            });
            if config.primary_profile_id.trim().is_empty() {
                config.primary_profile_id = "migrated-openai".into();
            }
        }
        normalize(config)
    }
}

impl<'de> Deserialize<'de> for AppConfig {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        StoredConfig::deserialize(deserializer).map(StoredConfig::into_config)
    }
}

/// A missing shortcut becomes `fallback`. An explicit empty string stays unbound.
fn migrate_hotkey(value: Option<String>, fallback: &str) -> String {
    match value {
        None => fallback.to_string(),
        Some(text) => text.trim().to_string(),
    }
}

pub fn normalize(mut config: AppConfig) -> AppConfig {
    config.hotkey = config.hotkey.trim().to_string();
    config.screenshot_hotkey = config.screenshot_hotkey.trim().to_string();
    config.inplace_hotkey = config.inplace_hotkey.trim().to_string();
    config.ocr_copy_hotkey = config.ocr_copy_hotkey.trim().to_string();
    config.type_hotkey = config.type_hotkey.trim().to_string();
    config.settings_hotkey = config.settings_hotkey.trim().to_string();
    config.annotate_hotkey = config.annotate_hotkey.trim().to_string();
    config.record_hotkey = config.record_hotkey.trim().to_string();
    config.note_hotkey = config.note_hotkey.trim().to_string();
    config.board_hotkey = config.board_hotkey.trim().to_string();
    config.todo_hotkey = config.todo_hotkey.trim().to_string();
    config.radial_hotkey = config.radial_hotkey.trim().to_string();
    config.annotate_save_dir = config.annotate_save_dir.trim().to_string();
    if !matches!(
        config.ocr_language.as_str(),
        "auto" | "zh-Hans" | "zh-Hant" | "en"
    ) {
        config.ocr_language = "auto".into();
    }
    if !matches!(config.ocr_engine.as_str(), "paddle" | "system") {
        config.ocr_engine = crate::ocr::default_engine().into();
    }
    // 设置 no longer offers a choice; a style picked before goes back to auto.
    config.tray_icon_style = "auto".into();
    if config.theme != "light" {
        config.theme = "dark".into();
    }
    if !matches!(config.record_resolution.as_str(), "source" | "1440" | "1080" | "720") {
        config.record_resolution = "1080".into();
    }
    if !matches!(config.record_quality.as_str(), "high" | "medium" | "low") {
        config.record_quality = "medium".into();
    }
    if !matches!(config.record_fps, 24 | 30 | 60) {
        config.record_fps = 60;
    }
    if config.source_language.trim().is_empty() {
        config.source_language = "auto".into();
    }
    if config.target_language.trim().is_empty() {
        config.target_language = "zh-CN".into();
    }
    config.version = 2;
    config.profiles.truncate(20);
    let mut seen = Vec::new();
    config.profiles.retain(|profile| {
        let id = profile.id.trim();
        if id.is_empty() || seen.iter().any(|existing: &String| existing == id) {
            return false;
        }
        seen.push(id.to_string());
        true
    });
    if config.profile(&config.primary_profile_id).is_none() {
        config.primary_profile_id.clear();
    }
    if config.profile(&config.backup_profile_id).is_none()
        || config.backup_profile_id == config.primary_profile_id
    {
        config.backup_profile_id.clear();
    }
    config
}

pub fn config_path(app: &AppHandle) -> Result<PathBuf, String> {
    let dir = app.path().app_config_dir().map_err(|err| err.to_string())?;
    Ok(dir.join("config.json"))
}

pub fn load_from(path: &Path) -> Result<AppConfig, String> {
    match std::fs::read(path) {
        Ok(bytes) => {
            serde_json::from_slice(&bytes).map_err(|err| format!("配置不是合法的 JSON：{err}"))
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(AppConfig::default()),
        Err(err) => Err(err.to_string()),
    }
}

pub fn save_to(path: &Path, config: &AppConfig) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent).map_err(|err| err.to_string())?;
        }
    }
    let body = serde_json::to_vec_pretty(config).map_err(|err| err.to_string())?;
    let tmp = path.with_added_extension("tmp");
    std::fs::write(&tmp, body).map_err(|err| err.to_string())?;
    std::fs::rename(&tmp, path).map_err(|err| err.to_string())?;
    Ok(())
}

fn validate(config: &AppConfig) -> Result<(), String> {
    let mut seen = Vec::new();
    for raw in [
        &config.hotkey,
        &config.screenshot_hotkey,
        &config.inplace_hotkey,
        &config.ocr_copy_hotkey,
        &config.type_hotkey,
        &config.settings_hotkey,
        &config.annotate_hotkey,
        &config.record_hotkey,
        &config.note_hotkey,
        &config.board_hotkey,
        &config.todo_hotkey,
    ] {
        let hotkey = raw.trim();
        if hotkey.is_empty() {
            continue;
        }
        if hotkey.len() > 64 {
            return Err("快捷键需要是一段不长的按键字符串".into());
        }
        let shortcut = crate::hotkey::parse_shortcut(hotkey)?;
        if seen.contains(&shortcut) {
            return Err("快捷键需要互不相同".into());
        }
        seen.push(shortcut);
    }
    // 超级快捷键 also takes a mouse chord such as Cmd+Click.
    let radial = config.radial_hotkey.trim();
    if !radial.is_empty() {
        if radial.len() > 64 {
            return Err("快捷键需要是一段不长的按键字符串".into());
        }
        if crate::hotkey::parse_mouse_chord(radial).is_none()
            && crate::hotkey::parse_shortcut(radial).is_err()
        {
            return Err(format!(
                "快捷键「{radial}」无法识别。示例：Ctrl+Alt+S 或 Cmd+Click"
            ));
        }
    }
    if config.source_language.trim().is_empty() || config.source_language.len() > 32 {
        return Err("源语言缺失或过长".into());
    }
    if config.target_language.trim().is_empty() || config.target_language.len() > 32 {
        return Err("目标语言缺失或过长".into());
    }
    if config.profiles.len() > 20 {
        return Err("最多添加 20 个引擎配置".into());
    }
    let mut seen = Vec::new();
    for profile in &config.profiles {
        if seen.iter().any(|id: &String| id == &profile.id) {
            return Err("引擎配置的标识重复".into());
        }
        seen.push(profile.id.clone());
        crate::translate::validate_profile(profile)?;
    }
    if !config.primary_profile_id.trim().is_empty()
        && config.profile(&config.primary_profile_id).is_none()
    {
        return Err("主引擎不存在".into());
    }
    if !config.backup_profile_id.trim().is_empty()
        && config.profile(&config.backup_profile_id).is_none()
    {
        return Err("备用引擎不存在".into());
    }
    if !config.primary_profile_id.is_empty()
        && config.primary_profile_id == config.backup_profile_id
    {
        return Err("主引擎和备用引擎需要是两个不同的配置".into());
    }
    if !matches!(
        config.ocr_language.as_str(),
        "auto" | "zh-Hans" | "zh-Hant" | "en"
    ) {
        return Err("识别语言无效".into());
    }
    Ok(())
}

#[tauri::command]
pub fn load_config(app: AppHandle) -> Result<AppConfig, String> {
    load_from(&config_path(&app)?)
}

#[tauri::command]
pub fn save_config(app: AppHandle, config: AppConfig) -> Result<(), String> {
    let config = normalize(config);
    validate(&config)?;
    save_to(&config_path(&app)?, &config)?;
    if let Err(err) = crate::hotkey::apply(&app) {
        eprintln!("[tip] 快捷键未更新：{err}");
    }
    crate::theme::apply(&app, &config.theme);
    let _ = app.emit("tip:config-changed", &config);
    crate::dock::nudge();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_path(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("tip-{name}-{}.json", std::process::id()))
    }

    fn ai_profile() -> EngineProfile {
        EngineProfile {
            id: "ai".into(),
            name: "DeepSeek".into(),
            provider: "openai_compatible".into(),
            api_key: "sk-local-test".into(),
            api_base_url: "https://api.deepseek.com/v1".into(),
            model: "deepseek-chat".into(),
            ..EngineProfile::default()
        }
    }

    #[test]
    fn missing_file_is_the_default() {
        let path = temp_path("missing");
        let _ = std::fs::remove_file(&path);
        let loaded = load_from(&path).unwrap();
        assert_eq!(loaded, AppConfig::default());
    }

    #[test]
    fn theme_defaults_to_dark_and_keeps_light() {
        let read = |json: &str| serde_json::from_str::<AppConfig>(json).unwrap().theme;
        assert_eq!(read("{}"), "dark");
        assert_eq!(read(r#"{"theme":"light"}"#), "light");
        assert_eq!(read(r#"{"theme":"sepia"}"#), "dark");
    }

    #[test]
    fn roundtrip_and_partial_json() {
        let path = temp_path("roundtrip");
        let mut edited = AppConfig::default();
        edited.hotkey = "Alt+T".to_string();
        edited.profiles = vec![ai_profile()];
        edited.primary_profile_id = "ai".into();
        save_to(&path, &edited).unwrap();
        let loaded = load_from(&path).unwrap();
        assert_eq!(loaded.hotkey, "Alt+T");
        assert_eq!(loaded.profiles[0].model, "deepseek-chat");
        assert_eq!(loaded.primary_profile_id, "ai");

        std::fs::write(&path, r#"{"targetLanguage":"ja"}"#).unwrap();
        let partial = load_from(&path).unwrap();
        assert_eq!(partial.target_language, "ja");
        assert_eq!(partial.hotkey, AppConfig::default().hotkey);
        assert!(partial.profiles.is_empty());
        assert_eq!(partial.primary_profile_id, "");
        assert!(partial.auto_translate_on_selection);
        assert_eq!(
            partial.screenshot_hotkey,
            crate::hotkey::default_screenshot_hotkey()
        );
        assert_eq!(
            partial.ocr_copy_hotkey,
            crate::hotkey::default_ocr_copy_hotkey()
        );
        assert_eq!(
            partial.inplace_hotkey,
            crate::hotkey::default_inplace_hotkey()
        );
        assert!(partial.type_hotkey.is_empty());
        assert!(partial.settings_hotkey.is_empty());
        assert_eq!(
            partial.annotate_hotkey,
            crate::hotkey::default_annotate_hotkey()
        );
        assert!(partial.annotate_save_dir.is_empty());
        assert_eq!(partial.ocr_language, "auto");
        assert!(!partial.ocr_auto_copy);
        assert_eq!(partial.ocr_engine, crate::ocr::default_engine());
        assert_eq!(partial.tray_icon_style, "auto");
        assert!(partial.auto_download_update);
        assert!(validate(&partial).is_ok());

        std::fs::write(&path, r#"{"autoTranslateOnSelection":false,"autoDownloadUpdate":false}"#).unwrap();
        let off = load_from(&path).unwrap();
        assert!(!off.auto_translate_on_selection);
        assert!(!off.auto_download_update);
        save_to(&path, &off).unwrap();
        let saved = load_from(&path).unwrap();
        assert!(!saved.auto_translate_on_selection);
        assert!(!saved.auto_download_update);

        std::fs::write(
            &path,
            r#"{"ocrAutoCopy":true,"ocrLanguage":"en","ocrEngine":"system"}"#,
        )
        .unwrap();
        let copied = load_from(&path).unwrap();
        assert!(copied.ocr_auto_copy);
        assert_eq!(copied.ocr_language, "en");
        assert_eq!(copied.ocr_engine, "system");
        std::fs::write(&path, r#"{"ocrEngine":"cloud"}"#).unwrap();
        assert_eq!(
            load_from(&path).unwrap().ocr_engine,
            crate::ocr::default_engine()
        );
        std::fs::write(&path, r#"{"trayIconStyle":"white"}"#).unwrap();
        assert_eq!(load_from(&path).unwrap().tray_icon_style, "auto", "a style picked before goes back to auto");
        let mut dup = AppConfig::default();
        dup.screenshot_hotkey = dup.hotkey.clone();
        assert!(validate(&dup).unwrap_err().contains("互不相同"));

        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(path.with_added_extension("tmp"));
    }

    #[test]
    fn legacy_openai_fields_become_a_profile() {
        let path = temp_path("legacy");
        std::fs::write(
            &path,
            r#"{"engine":"openai_compatible","apiBaseUrl":"https://api.deepseek.com/v1","apiKey":"sk-local-test","model":"deepseek-chat"}"#,
        )
        .unwrap();
        let loaded = load_from(&path).unwrap();
        assert_eq!(loaded.profiles.len(), 1);
        assert_eq!(loaded.profiles[0].provider, "openai_compatible");
        assert_eq!(loaded.profiles[0].api_key, "sk-local-test");
        assert_eq!(loaded.primary_profile_id, "migrated-openai");
        assert!(validate(&loaded).is_ok());
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn dangling_primary_and_backup_are_cleared() {
        let mut config = AppConfig::default();
        config.primary_profile_id = "gone".into();
        config.backup_profile_id = "gone".into();
        let config = normalize(config);
        assert_eq!(config.primary_profile_id, "");
        assert_eq!(config.backup_profile_id, "");
        assert!(validate(&config).is_ok());
    }

    #[test]
    fn corrupt_file_is_an_error() {
        let path = temp_path("corrupt");
        std::fs::write(&path, "not-json").unwrap();
        assert!(load_from(&path).is_err());
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn blank_hotkey_stays_unbound_and_a_long_one_is_rejected() {
        let path = temp_path("blank-hotkey");
        std::fs::write(&path, r#"{"hotkey":"","typeHotkey":"Alt+I"}"#).unwrap();
        let loaded = load_from(&path).unwrap();
        assert!(loaded.hotkey.is_empty());
        assert_eq!(loaded.type_hotkey, "Alt+I");
        assert_eq!(
            loaded.screenshot_hotkey,
            crate::hotkey::default_screenshot_hotkey()
        );
        assert!(validate(&loaded).is_ok());
        let mut config = AppConfig::default();
        config.hotkey = "   ".to_string();
        let config = normalize(config);
        assert!(config.hotkey.is_empty());
        assert!(validate(&config).is_ok());
        let mut config = AppConfig::default();
        config.hotkey = "x".repeat(80);
        assert!(validate(&config).is_err());
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn rejects_a_profile_without_its_key() {
        let mut config = AppConfig::default();
        let mut profile = ai_profile();
        profile.api_key.clear();
        config.profiles = vec![profile];
        let err = validate(&config).unwrap_err();
        assert!(err.contains("密钥"));
        assert!(!err.contains("sk-local"));
    }
}
