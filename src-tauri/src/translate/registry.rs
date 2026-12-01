//! Provider ids shared by settings and the translate command.

use crate::config::EngineProfile;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Provider {
    pub id: &'static str,
    pub category: &'static str,
    pub label: &'static str,
}

pub const PROVIDERS: &[Provider] = &[
    Provider {
        id: "baidu",
        category: "machine",
        label: "百度翻译",
    },
    Provider {
        id: "tencent",
        category: "machine",
        label: "腾讯翻译君",
    },
    Provider {
        id: "microsoft",
        category: "machine",
        label: "微软 Translator",
    },
    Provider {
        id: "deepl",
        category: "machine",
        label: "DeepL（API）",
    },
    Provider {
        id: "openai_compatible",
        category: "ai",
        label: "OpenAI 兼容",
    },
    Provider {
        id: "tip_cloud",
        category: "cloud",
        label: "Tip 云翻译",
    },
];

pub fn find(id: &str) -> Option<&'static Provider> {
    PROVIDERS.iter().find(|provider| provider.id == id)
}

/// Locked category names. The settings UI renders the same strings; tests pin them.
#[cfg_attr(not(test), allow(dead_code))]
pub fn category_label(category: &str) -> &'static str {
    match category {
        "machine" => "机器翻译",
        "ai" => "AI 翻译",
        "cloud" => "云翻译",
        _ => "翻译",
    }
}

pub fn validate_profile(profile: &EngineProfile) -> Result<(), String> {
    let name = profile.name.trim();
    if name.is_empty() || name.chars().count() > 48 || name.chars().any(char::is_control) {
        return Err("请填写引擎配置的名称".into());
    }
    let id = profile.id.trim();
    if id.is_empty()
        || id.len() > 40
        || !id
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '-')
    {
        return Err("引擎配置的标识无效".into());
    }
    let Some(provider) = find(profile.provider.trim()) else {
        return Err(format!("「{name}」使用了未知的翻译服务"));
    };
    match provider.id {
        "baidu" => {
            require_token(&profile.app_id, &format!("「{name}」请填写 App ID"))?;
            require_secret(&profile.api_key, &format!("「{name}」请填写密钥"))?;
        }
        "tencent" => {
            require_token(&profile.app_id, &format!("「{name}」请填写 SecretId"))?;
            require_secret(&profile.secret, &format!("「{name}」请填写 SecretKey"))?;
        }
        "microsoft" => {
            require_secret(&profile.api_key, &format!("「{name}」请填写密钥"))?;
            if !profile.region.trim().is_empty() {
                require_token(&profile.region, &format!("「{name}」的区域格式不正确"))?;
            }
        }
        "deepl" => {
            require_secret(&profile.api_key, &format!("「{name}」请填写密钥"))?;
            if !profile.api_base_url.trim().is_empty() {
                super::openai_base_url(&profile.api_base_url)?;
            }
        }
        "openai_compatible" => {
            super::openai_base_url(&profile.api_base_url)?;
            require_secret(&profile.api_key, &format!("「{name}」请填写 API 密钥"))?;
            require_model(&profile.model, &format!("「{name}」请填写模型名"))?;
            super::parse_extra_headers(&profile.extra_headers)?;
        }
        // Uses the signed-in Tip account from account.json; nothing to fill in.
        "tip_cloud" => {}
        _ => return Err(format!("「{name}」使用了未知的翻译服务")),
    }
    Ok(())
}

fn require_secret(value: &str, message: &str) -> Result<(), String> {
    let value = value.trim();
    if value.is_empty() || value.chars().any(char::is_whitespace) || value.len() > 512 {
        return Err(message.into());
    }
    Ok(())
}

fn require_token(value: &str, message: &str) -> Result<(), String> {
    let value = value.trim();
    if value.is_empty()
        || value.len() > 128
        || !value
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '-')
    {
        return Err(message.into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn microsoft_key_is_required() {
        let mut profile = crate::config::EngineProfile::default();
        profile.id = "ms".into();
        profile.name = "微软".into();
        profile.provider = "microsoft".into();
        let err = validate_profile(&profile).unwrap_err();
        assert!(err.contains("密钥"));
        profile.api_key = "azure-key".into();
        assert!(validate_profile(&profile).is_ok());
        profile.region = "east asia".into();
        let err = validate_profile(&profile).unwrap_err();
        assert!(err.contains("区域"));
        profile.region.clear();
        profile.api_key = "bad key".into();
        let err = validate_profile(&profile).unwrap_err();
        assert!(err.contains("密钥"));
    }

    #[test]
    fn category_names_are_locked() {
        assert_eq!(category_label("machine"), "机器翻译");
        assert_eq!(category_label("ai"), "AI 翻译");
        assert_eq!(category_label("cloud"), "云翻译");
        assert!(PROVIDERS.iter().any(|item| item.label == "Tip 云翻译"));
        assert!(PROVIDERS.iter().any(|item| item.label == "百度翻译"));
        assert!(PROVIDERS.iter().any(|item| item.label == "腾讯翻译君"));
        assert!(PROVIDERS.iter().any(|item| item.label == "微软 Translator"));
        assert!(PROVIDERS.iter().any(|item| item.label == "DeepL（API）"));
        assert!(PROVIDERS.iter().any(|item| item.label == "OpenAI 兼容"));
    }
}

fn require_model(value: &str, message: &str) -> Result<(), String> {
    let value = value.trim();
    if value.is_empty() || value.chars().count() > 128 || value.chars().any(char::is_control) {
        return Err(message.into());
    }
    Ok(())
}
