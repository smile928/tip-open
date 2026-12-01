//! Classic machine-translation providers.
//!
//! Microsoft Translator is wired. The other providers still save their
//! settings and fail the request so a backup engine can run.

use super::registry::{self, find};
use super::{EngineError, TranslateRequest};
use crate::config::EngineProfile;

pub fn attempt(
    profile: &EngineProfile,
    request: &TranslateRequest<'_>,
) -> Result<String, EngineError> {
    registry::validate_profile(profile).map_err(EngineError::Local)?;
    if profile.provider.trim() == "microsoft" {
        return super::microsoft::translate(profile, request);
    }
    let _ = request;
    let label = find(profile.provider.trim())
        .map(|item| item.label)
        .unwrap_or("机器翻译");
    Err(EngineError::Remote(format!(
        "「{label}」还没有接通网络请求。配置已保存。"
    )))
}
