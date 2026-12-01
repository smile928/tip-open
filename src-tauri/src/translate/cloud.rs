//! Tip 账号 and the built-in engine (`tip_cloud`).
//!
//! The session lives in `account.json` beside `config.json`, apart from the
//! settings, so an autosave of settings never overwrites a fresh sign-in.
//! The token never reaches a webview.
//!
//! Calls go to `/api/tip/**`. Success is `{code:0, message, data, traceId}`.
//! A non-zero `code` is the error, and `message` is already Chinese.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager, Runtime};

use super::{EngineError, TranslateRequest};

/// Public Tip API. A local run can override this with `TIP_SERVER`.
/// Empty on purpose: the open-source build ships without a cloud service.
/// Set `TIP_SERVER` to an http(s) address to point it at your own backend.
pub const DEFAULT_SERVER: &str = "";
const BODY_LIMIT: u64 = 256 * 1024;

static ACCOUNT_FILE: OnceLock<PathBuf> = OnceLock::new();

pub fn init<R: Runtime>(app: &AppHandle<R>) {
    if let Ok(dir) = app.path().app_config_dir() {
        let _ = ACCOUNT_FILE.set(dir.join("account.json"));
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
struct Account {
    server_url: String,
    email: String,
    token: String,
    /// Cached from `/api/tip/me`. `"pro"` is the subscription.
    #[serde(default)]
    plan: String,
    /// Full profile from the last sign-in. The account page reads this and does not ask again.
    #[serde(default)]
    profile: Option<Usage>,
    /// Avatar data URL saved with the profile. Empty when the account has none.
    #[serde(default)]
    avatar: String,
}

impl Account {
    fn view(&self) -> AccountView {
        AccountView {
            server_url: self.server_url.clone(),
            email: self.email.clone(),
            signed_in: !self.token.is_empty(),
        }
    }

    fn server(&self) -> &'static str {
        api_server()
    }
}

/// `TIP_SERVER` wins when it is an http(s) address, so a local desktop can
/// talk to the local API without changing the public default.
fn api_server() -> &'static str {
    static SERVER: OnceLock<String> = OnceLock::new();
    SERVER
        .get_or_init(|| {
            std::env::var("TIP_SERVER")
                .ok()
                .map(|value| value.trim().trim_end_matches('/').to_string())
                .filter(|value| value.starts_with("http://") || value.starts_with("https://"))
                .unwrap_or_else(|| DEFAULT_SERVER.to_string())
        })
        .as_str()
}

/// What the settings window sees. No token.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AccountView {
    pub server_url: String,
    pub email: String,
    pub signed_in: bool,
}

/// `GET /api/tip/me`. The webview receives camelCase.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub struct Usage {
    pub email: String,
    /// Shown on the account card. Empty on older servers.
    #[serde(default)]
    pub nickname: String,
    pub plan: String,
    /// RFC 3339. Set while a membership runs, and after it lapses.
    #[serde(default, alias = "plan_expires_at")]
    pub plan_expires_at: Option<String>,
    /// Characters included with a subscription this calendar month. `0` when there is none.
    #[serde(default, alias = "monthly_limit")]
    pub monthly_limit: i64,
    /// Characters the server has already counted this month.
    #[serde(default, alias = "used_month")]
    pub used_month: i64,
    /// Bound phone. Empty on older servers.
    #[serde(default)]
    pub phone: String,
    #[serde(default, alias = "has_avatar")]
    pub has_avatar: bool,
}

/// `GET /api/tip/plans`, for the comparison shown before sign-in.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Plans {
    #[serde(alias = "pro_monthly_chars")]
    pub pro_monthly_chars: i64,
    /// Display only. Missing on an older server means the free look.
    #[serde(default = "promo_free_by_default", alias = "promo_free")]
    pub promo_free: bool,
}

fn promo_free_by_default() -> bool {
    true
}

const BAD_CREDENTIALS: &str = "邮箱或密码不对";

#[derive(Deserialize)]
struct TokenReply {
    token: String,
}

#[derive(Deserialize)]
struct TranslateReply {
    text: String,
}

/// A failed call. `expired` means the server no longer accepts the token.
#[derive(Debug)]
struct Failure {
    message: String,
    expired: bool,
    quota: bool,
}

impl Failure {
    fn plain(message: impl Into<String>) -> Self {
        Self { message: message.into(), expired: false, quota: false }
    }
}

fn account_file() -> Result<&'static Path, String> {
    ACCOUNT_FILE
        .get()
        .map(PathBuf::as_path)
        .ok_or_else(|| "找不到账号文件的位置".to_string())
}

pub fn signed_in() -> bool {
    !load().token.is_empty()
}

pub enum Gate {
    Open,
    SignIn,
    Subscribe,
}

/// `subscription` is true for features that also need the pro plan.
pub fn gate(subscription: bool) -> Gate {
    let account = load();
    if account.token.is_empty() {
        return Gate::SignIn;
    }
    if subscription && account.plan != "pro" {
        return Gate::Subscribe;
    }
    Gate::Open
}

fn remember_profile(usage: &Usage) {
    let mut account = load();
    account.plan = usage.plan.clone();
    account.profile = Some(usage.clone());
    let _ = save(&account);
}

/// Ask for the profile once, while the token from this sign-in is already on `account`.
fn pull_profile(account: &mut Account) {
    let Ok(raw) = call(account.server(), "/api/tip/me", Some(&account.token), None) else {
        return;
    };
    let Ok(usage) = parse::<Usage>(&raw) else {
        return;
    };
    account.plan = usage.plan.clone();
    account.avatar.clear();
    if usage.has_avatar {
        if let Ok(raw) = call(account.server(), "/api/tip/me/avatar", Some(&account.token), None) {
            if let Ok(reply) = parse::<AvatarReply>(&raw) {
                account.avatar = reply.image;
            }
        }
    }
    account.profile = Some(usage);
}

fn empty_account(email: String) -> Account {
    Account { email, ..Account::default() }
}

fn finish_sign_in(account: &mut Account) -> Result<(), String> {
    pull_profile(account);
    save(account)
}

fn note_month(used: i64, limit: i64) {
    if limit <= 0 {
        return;
    }
    let mut account = load();
    let Some(profile) = account.profile.as_mut() else {
        return;
    };
    profile.used_month = used;
    profile.monthly_limit = limit;
    let _ = save(&account);
}

fn load() -> Account {
    account_file()
        .ok()
        .and_then(|path| std::fs::read(path).ok())
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

fn save(account: &Account) -> Result<(), String> {
    let path = account_file()?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|err| err.to_string())?;
    }
    let body = serde_json::to_vec_pretty(account).map_err(|err| err.to_string())?;
    let tmp = path.with_added_extension("tmp");
    std::fs::write(&tmp, body).map_err(|err| err.to_string())?;
    std::fs::rename(&tmp, path).map_err(|err| err.to_string())
}

fn forget_token() {
    let mut account = load();
    if !account.token.is_empty() {
        account.token.clear();
        account.plan.clear();
        account.profile = None;
        account.avatar.clear();
        let _ = save(&account);
    }
}

fn agent(timeout: Duration) -> ureq::Agent {
    let config = ureq::Agent::config_builder()
        .timeout_global(Some(timeout))
        .http_status_as_error(false)
        .build();
    ureq::Agent::new_with_config(config)
}

fn transport_failure(err: ureq::Error) -> Failure {
    Failure::plain(match err {
        ureq::Error::Timeout(_) => "连接 Tip 服务器超时",
        _ => "连不上 Tip 服务器",
    })
}

/// One request to the Tip server. `body` makes it a POST.
fn call(
    server: &str,
    path: &str,
    token: Option<&str>,
    body: Option<&serde_json::Value>,
) -> Result<String, Failure> {
    call_inner(server, path, token, body, None, BODY_LIMIT)
}

/// Sync payloads are larger than a translation, and name the device that signed them.
pub(crate) fn call_sync(
    path: &str,
    body: Option<&serde_json::Value>,
    device_id: &str,
) -> Result<serde_json::Value, String> {
    let account = load();
    if account.token.is_empty() {
        return Err("还没有登录".to_string());
    }
    let raw = call_inner(
        account.server(),
        path,
        Some(&account.token),
        body,
        Some(device_id),
        4 * 1024 * 1024,
    )
    .map_err(|failure| {
        if failure.expired {
            forget_token();
        }
        failure.message
    })?;
    serde_json::from_str(&raw).map_err(|_| "Tip 服务器的回复格式不对".to_string())
}

pub(crate) fn put_sync_blob(device_id: &str, hash: &str, bytes: &[u8]) -> Result<(), String> {
    let account = load();
    if account.token.is_empty() {
        return Err("还没有登录".to_string());
    }
    let path = format!("/api/tip/sync/blob/{hash}");
    let (status, body) = call_binary(&account, &path, Some(bytes), device_id, 64 * 1024)?;
    binary_result(status, &body).map(|_| ())
}

pub(crate) fn get_sync_blob(device_id: &str, hash: &str) -> Result<Vec<u8>, String> {
    let account = load();
    if account.token.is_empty() {
        return Err("还没有登录".to_string());
    }
    let path = format!("/api/tip/sync/blob/{hash}");
    let limit = (8 * 1024 * 1024 + 64) as u64;
    let (status, body) = call_binary(&account, &path, None, device_id, limit)?;
    if (200..300).contains(&status) {
        return Ok(body);
    }
    binary_result(status, &body).map(|_| Vec::new())
}

fn call_binary(
    account: &Account,
    path: &str,
    body: Option<&[u8]>,
    device_id: &str,
    limit: u64,
) -> Result<(u16, Vec<u8>), String> {
    let url = format!("{}{path}", account.server());
    let agent = agent(Duration::from_secs(45));
    let result = if let Some(bytes) = body {
        agent
            .put(&url)
            .header("User-Agent", "Tip/0.1")
            .header("Authorization", format!("Bearer {}", account.token))
            .header("X-Tip-Device", device_id)
            .header("Content-Type", "application/octet-stream")
            .send(bytes)
    } else {
        agent
            .get(&url)
            .header("User-Agent", "Tip/0.1")
            .header("Authorization", format!("Bearer {}", account.token))
            .header("X-Tip-Device", device_id)
            .call()
    };
    let mut response = result.map_err(|err| transport_failure(err).message)?;
    let status = response.status().as_u16();
    let bytes = response
        .body_mut()
        .with_config()
        .limit(limit)
        .read_to_vec()
        .map_err(|_| "Tip 服务器的回复读不出来".to_string())?;
    Ok((status, bytes))
}

fn binary_result(status: u16, body: &[u8]) -> Result<String, String> {
    let raw = String::from_utf8_lossy(body);
    interpret(status, &raw).map_err(|failure| {
        if failure.expired {
            forget_token();
        }
        failure.message
    })
}

fn call_inner(
    server: &str,
    path: &str,
    token: Option<&str>,
    body: Option<&serde_json::Value>,
    device_id: Option<&str>,
    limit: u64,
) -> Result<String, Failure> {
    let url = format!("{server}{path}");
    let agent = agent(Duration::from_secs(45));
    let result = match body {
        Some(body) => {
            let mut request = agent.post(&url).header("User-Agent", "Tip/0.1");
            if let Some(token) = token {
                request = request.header("Authorization", format!("Bearer {token}"));
            }
            if let Some(device_id) = device_id {
                request = request.header("X-Tip-Device", device_id);
            }
            request.send_json(body)
        }
        None => {
            let mut request = agent.get(&url).header("User-Agent", "Tip/0.1");
            if let Some(token) = token {
                request = request.header("Authorization", format!("Bearer {token}"));
            }
            if let Some(device_id) = device_id {
                request = request.header("X-Tip-Device", device_id);
            }
            request.call()
        }
    };
    let mut response = result.map_err(transport_failure)?;
    let status = response.status().as_u16();
    let raw = response
        .body_mut()
        .with_config()
        .limit(limit)
        .read_to_string()
        .map_err(|_| Failure::plain("Tip 服务器的回复读不出来"))?;
    interpret(status, &raw)
}

/// Success returns the `data` object. `code != 0` is a failure even on HTTP 200.
fn interpret(status: u16, raw: &str) -> Result<String, Failure> {
    let value: serde_json::Value = match serde_json::from_str(raw) {
        Ok(value) => value,
        Err(_) => {
            return Err(Failure::plain(if (200..300).contains(&status) {
                "Tip 服务器的回复格式不对".into()
            } else {
                format!("Tip 服务器出错（HTTP {status}）")
            }));
        }
    };
    match value.get("code").and_then(|code| code.as_i64()) {
        Some(0) => Ok(value.get("data").cloned().unwrap_or(serde_json::Value::Null).to_string()),
        Some(code) => Err(from_code(code, value["message"].as_str().unwrap_or(""))),
        None if (200..300).contains(&status) => Err(stream_event_failure(&value)),
        None => Err(Failure::plain(format!("Tip 服务器出错（HTTP {status}）"))),
    }
}

fn from_code(code: i64, message: &str) -> Failure {
    let text = if message.is_empty() { format!("Tip 服务器出错（{code}）") } else { message.to_string() };
    Failure {
        expired: code == 401 && text != BAD_CREDENTIALS,
        quota: code == 3001,
        message: text,
    }
}

/// A stream `error` event from a server that has not picked up the envelope yet.
fn stream_event_failure(value: &serde_json::Value) -> Failure {
    match value["error"].as_str().unwrap_or_default() {
        "quota_exceeded" => Failure {
            message: "今天的翻译额度用完了".into(),
            expired: false,
            quota: true,
        },
        "upstream_failed" => Failure::plain("云翻译服务暂时不可用，稍后再试"),
        _ => Failure::plain("Tip 服务器的回复格式不对"),
    }
}

fn parse<T: serde::de::DeserializeOwned>(raw: &str) -> Result<T, Failure> {
    serde_json::from_str(raw).map_err(|_| Failure::plain("Tip 服务器的回复格式不对"))
}

/// The `tip_cloud` engine without live output.
pub fn translate(request: &TranslateRequest<'_>) -> Result<String, EngineError> {
    translate_stream(request, &|_| {})
}

/// The `tip_cloud` engine. `on_delta` gets each piece as the server streams it;
/// the return value is the whole translation. Not signed in is a local miss;
/// anything the server refuses (quota, outage, expired session) lets the
/// backup engine run.
pub fn translate_stream(
    request: &TranslateRequest<'_>,
    on_delta: &dyn Fn(&str),
) -> Result<String, EngineError> {
    // A patched binary must not reach the paid endpoint.
    if crate::integrity::tampered() {
        return Err(EngineError::Local("应用被修改，云翻译已停用".into()));
    }
    let account = load();
    if account.token.is_empty() {
        return Err(EngineError::Local(
            "还没有登录 Tip 账号。打开设置的「引擎设置」，在「云翻译」里登录。".into(),
        ));
    }
    let source = match request.source_lang {
        "" | "auto" => "auto",
        code => super::openai::language_name(code),
    };
    let body = serde_json::json!({
        "text": request.text,
        "source": source,
        "target": super::openai::language_name(request.target_lang),
    });
    stream_from(&account, &body, on_delta).map_err(|failure| {
        if failure.expired {
            forget_token();
        }
        if failure.quota {
            eprintln!("[tip] tip_cloud quota exceeded");
        }
        EngineError::Remote(failure.message)
    })
}

/// `POST /api/tip/translate/stream` and read its server-sent events.
fn stream_from(
    account: &Account,
    body: &serde_json::Value,
    on_delta: &dyn Fn(&str),
) -> Result<String, Failure> {
    use std::io::BufRead;

    let mut response = agent(Duration::from_secs(120))
        .post(format!("{}/api/tip/translate/stream", account.server()))
        .header("User-Agent", "Tip/0.1")
        .header("Accept", "text/event-stream")
        .header("Authorization", format!("Bearer {}", account.token))
        .send_json(body)
        .map_err(transport_failure)?;
    let status = response.status().as_u16();
    let content_type = response
        .headers()
        .get("content-type")
        .and_then(|value| value.to_str().ok())
        .unwrap_or("");
    if !content_type.contains("text/event-stream") {
        let raw = response
            .body_mut()
            .with_config()
            .limit(BODY_LIMIT)
            .read_to_string()
            .unwrap_or_default();
        return match interpret(status, &raw) {
            Err(failure) => Err(failure),
            Ok(_) => Err(Failure::plain("Tip 服务器的回复格式不对")),
        };
    }

    let broken = || Failure::plain("翻译中途断开了");
    let reader = std::io::BufReader::new(response.body_mut().with_config().limit(BODY_LIMIT).reader());
    let mut sse = SseReader::default();
    let mut text = String::new();
    for line in reader.lines() {
        let line = line.map_err(|_| broken())?;
        let Some((event, data)) = sse.line(&line) else {
            continue;
        };
        match event.as_str() {
            "delta" => {
                let piece: TranslateReply = parse(&data)?;
                text.push_str(&piece.text);
                on_delta(&piece.text);
            }
            "done" => {
                let text = text.trim();
                if text.is_empty() {
                    return Err(Failure::plain("接口没有返回译文"));
                }
                if let Ok(note) = serde_json::from_str::<MonthNote>(&data) {
                    note_month(note.used_month, note.monthly_limit);
                }
                return Ok(text.to_string());
            }
            "error" => {
                return Err(match interpret(status, &data) {
                    Err(failure) => failure,
                    Ok(_) => Failure::plain("Tip 服务器的回复格式不对"),
                });
            }
            _ => {}
        }
    }
    Err(broken())
}

/// Collects `event:` and `data:` lines until a blank line ends the event.
#[derive(Default)]
struct SseReader {
    event: String,
    data: String,
}

impl SseReader {
    fn line(&mut self, line: &str) -> Option<(String, String)> {
        let line = line.trim_end_matches('\r');
        if line.is_empty() {
            if self.event.is_empty() && self.data.is_empty() {
                return None;
            }
            let event = std::mem::take(&mut self.event);
            let event = if event.is_empty() { "message".to_string() } else { event };
            return Some((event, std::mem::take(&mut self.data)));
        }
        if let Some(value) = line.strip_prefix("event:") {
            self.event = value.trim().to_string();
        } else if let Some(value) = line.strip_prefix("data:") {
            if !self.data.is_empty() {
                self.data.push('\n');
            }
            self.data.push_str(value.strip_prefix(' ').unwrap_or(value));
        }
        None
    }
}

#[tauri::command]
pub fn cloud_account() -> AccountView {
    load().view()
}

#[tauri::command]
pub async fn cloud_sign_in(
    app: AppHandle,
    email: String,
    password: String,
    register: bool,
) -> Result<AccountView, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let email = email.trim().to_lowercase();
        if email.is_empty() || password.is_empty() {
            return Err("请填写邮箱和密码".to_string());
        }
        let mut account = empty_account(email);
        let path = if register { "/api/tip/auth/register" } else { "/api/tip/auth/login" };
        let body = serde_json::json!({ "email": account.email, "password": password });
        let raw = call(account.server(), path, None, Some(&body)).map_err(|f| f.message)?;
        let reply: TokenReply = parse(&raw).map_err(|f| f.message)?;
        account.token = reply.token;
        finish_sign_in(&mut account)?;
        eprintln!("[tip] signed in to {} register={register}", account.server());
        crate::notes::restore(&app);
        Ok(account.view())
    })
    .await
    .map_err(|err| err.to_string())?
}

/// Image captcha from `POST /api/tip/auth/captcha` or the SMS captcha route.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct SmsChallenge {
    #[serde(default)]
    pub captcha_id: String,
    #[serde(default)]
    pub image_base64: String,
    #[serde(default)]
    pub retry_after: i64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SmsSent {
    #[serde(default)]
    retry_after: i64,
}

#[tauri::command]
pub async fn cloud_sms_captcha(phone: String) -> Result<SmsChallenge, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let phone = phone.trim().to_string();
        if phone.is_empty() {
            return Err("请填写手机号".to_string());
        }
        let body = serde_json::json!({ "phone": phone });
        let raw = call(api_server(), "/api/tip/auth/sms/captcha", None, Some(&body)).map_err(|f| f.message)?;
        parse(&raw).map_err(|f| f.message)
    })
    .await
    .map_err(|err| err.to_string())?
}

#[tauri::command]
pub async fn cloud_sms_send(phone: String, captcha_id: String, captcha_code: String) -> Result<i64, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let phone = phone.trim().to_string();
        if phone.is_empty() {
            return Err("请填写手机号".to_string());
        }
        let body = serde_json::json!({ "phone": phone, "captchaId": captcha_id, "captchaCode": captcha_code });
        let raw = call(api_server(), "/api/tip/auth/sms/send", None, Some(&body)).map_err(|f| f.message)?;
        let sent: SmsSent = parse(&raw).map_err(|f| f.message)?;
        Ok(sent.retry_after)
    })
    .await
    .map_err(|err| err.to_string())?
}

#[tauri::command]
pub async fn cloud_sms_login(app: AppHandle, phone: String, code: String) -> Result<AccountView, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let phone = phone.trim().to_string();
        let code = code.trim().to_string();
        if phone.is_empty() || code.is_empty() {
            return Err("请填写手机号和验证码".to_string());
        }
        let mut account = empty_account(phone.clone());
        let body = serde_json::json!({ "phone": phone, "code": code });
        let raw = call(api_server(), "/api/tip/auth/sms/login", None, Some(&body)).map_err(|f| f.message)?;
        let reply: TokenReply = parse(&raw).map_err(|f| f.message)?;
        account.token = reply.token;
        finish_sign_in(&mut account)?;
        eprintln!("[tip] signed in by sms");
        crate::notes::restore(&app);
        Ok(account.view())
    })
    .await
    .map_err(|err| err.to_string())?
}

#[tauri::command]
pub async fn cloud_login_captcha() -> Result<SmsChallenge, String> {
    blocking(|| {
        let body = serde_json::json!({});
        let raw = call(api_server(), "/api/tip/auth/captcha", None, Some(&body)).map_err(|f| f.message)?;
        parse(&raw).map_err(|f| f.message)
    })
    .await
}

#[tauri::command]
pub async fn cloud_password_login(
    app: AppHandle,
    phone: String,
    password: String,
) -> Result<AccountView, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let phone = phone.trim().to_string();
        if phone.is_empty() || password.is_empty() {
            return Err("请填写手机号和密码".to_string());
        }
        let mut account = empty_account(phone.clone());
        let body = serde_json::json!({
            "phone": phone,
            "password": password,
        });
        let raw = call(api_server(), "/api/tip/auth/login", None, Some(&body)).map_err(|f| f.message)?;
        let reply: TokenReply = parse(&raw).map_err(|f| f.message)?;
        account.token = reply.token;
        finish_sign_in(&mut account)?;
        eprintln!("[tip] signed in by password");
        crate::notes::restore(&app);
        Ok(account.view())
    })
    .await
    .map_err(|err| err.to_string())?
}

#[tauri::command]
pub async fn cloud_phone_register(phone: String, code: String, password: String) -> Result<(), String> {
    blocking(move || {
        let phone = phone.trim().to_string();
        let code = code.trim().to_string();
        if phone.is_empty() || code.is_empty() || password.is_empty() {
            return Err("请填写手机号、验证码和密码".to_string());
        }
        let body = serde_json::json!({ "phone": phone, "code": code, "password": password });
        call(api_server(), "/api/tip/auth/register", None, Some(&body)).map_err(|f| f.message)?;
        Ok(())
    })
    .await
}

#[tauri::command]
pub async fn cloud_password_reset(phone: String, code: String, password: String) -> Result<(), String> {
    blocking(move || {
        let body = serde_json::json!({
            "phone": phone.trim(),
            "code": code.trim(),
            "password": password,
        });
        call(api_server(), "/api/tip/auth/password/reset", None, Some(&body)).map_err(|f| f.message)?;
        Ok(())
    })
    .await
}

#[tauri::command]
pub async fn cloud_update_profile(nickname: String) -> Result<Usage, String> {
    blocking(move || {
        let body = serde_json::json!({ "nickname": nickname });
        let usage = parse::<Usage>(&call_signed_in("/api/tip/me/profile", Some(&body))?).map_err(|f| f.message)?;
        remember_profile(&usage);
        Ok(usage)
    })
    .await
}

#[tauri::command]
pub async fn cloud_update_avatar(image: String) -> Result<Usage, String> {
    blocking(move || {
        let body = serde_json::json!({ "image": image });
        let usage = parse::<Usage>(&call_signed_in("/api/tip/me/avatar", Some(&body))?).map_err(|f| f.message)?;
        let mut account = load();
        account.plan = usage.plan.clone();
        account.profile = Some(usage.clone());
        account.avatar = image;
        save(&account)?;
        Ok(usage)
    })
    .await
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct MonthNote {
    #[serde(default)]
    used_month: i64,
    #[serde(default)]
    monthly_limit: i64,
}

#[derive(Deserialize)]
struct AvatarReply {
    #[serde(default)]
    image: String,
}

#[tauri::command]
pub fn cloud_avatar() -> Result<String, String> {
    Ok(load().avatar)
}

#[tauri::command]
pub fn cloud_sign_out(app: AppHandle) -> Result<AccountView, String> {
    let mut account = load();
    account.token.clear();
    account.plan.clear();
    account.profile = None;
    account.avatar.clear();
    save(&account)?;
    crate::notes::close_all(&app);
    Ok(account.view())
}

/// A signed-in call. An expired session signs out; a wrong password in a
/// password-confirmed call says so instead of mentioning the email.
fn call_signed_in(path: &str, body: Option<&serde_json::Value>) -> Result<String, String> {
    let account = load();
    if account.token.is_empty() {
        return Err("还没有登录".to_string());
    }
    call(account.server(), path, Some(&account.token), body).map_err(|failure| {
        if failure.expired {
            forget_token();
        }
        if failure.message == BAD_CREDENTIALS {
            "密码不对".to_string()
        } else {
            failure.message
        }
    })
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(work)
        .await
        .map_err(|err| err.to_string())?
}

#[tauri::command]
pub async fn cloud_usage() -> Result<Usage, String> {
    blocking(stored_usage).await
}

fn stored_usage() -> Result<Usage, String> {
    let mut account = load();
    if account.token.is_empty() {
        return Err("还没有登录".to_string());
    }
    if let Some(profile) = account.profile.clone() {
        return Ok(profile);
    }
    // A session saved before profiles were cached has a token and nothing else.
    // Fill it once. Later visits read the file.
    pull_profile(&mut account);
    let _ = save(&account);
    if let Some(profile) = account.profile {
        return Ok(profile);
    }
    Ok(Usage { email: account.email, plan: account.plan, ..Usage::default() })
}

#[tauri::command]
pub async fn cloud_plans() -> Result<Plans, String> {
    blocking(|| {
        let account = load();
        let raw = call(account.server(), "/api/tip/plans", None, None).map_err(|f| f.message)?;
        parse::<Plans>(&raw).map_err(|f| f.message)
    })
    .await
}

#[tauri::command]
pub async fn cloud_redeem(code: String) -> Result<Usage, String> {
    blocking(move || {
        if code.trim().is_empty() {
            return Err("请填写兑换码".to_string());
        }
        let body = serde_json::json!({ "code": code });
        let usage = parse::<Usage>(&call_signed_in("/api/tip/me/redeem", Some(&body))?).map_err(|f| f.message)?;
        remember_profile(&usage);
        Ok(usage)
    })
    .await
}

#[tauri::command]
pub async fn cloud_change_password(code: String, new_password: String) -> Result<(), String> {
    blocking(move || {
        if code.trim().is_empty() || new_password.is_empty() {
            return Err("请填写验证码和新密码".to_string());
        }
        let body = serde_json::json!({ "code": code.trim(), "newPassword": new_password });
        let raw = call_signed_in("/api/tip/me/password", Some(&body))?;
        // The server drops every other device and returns a token that stays valid here.
        if let Ok(reply) = serde_json::from_str::<TokenReply>(&raw) {
            if !reply.token.is_empty() {
                let mut account = load();
                account.token = reply.token;
                save(&account)?;
            }
        }
        Ok(())
    })
    .await
}

/// One heartbeat. `session` is `ok`, `revoked`, or `anonymous`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Heartbeat {
    pub session: String,
    pub message: String,
    pub update: Option<UpdateNotice>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateNotice {
    pub version: String,
    pub notes: String,
    pub path: String,
    pub name: String,
}

#[derive(Deserialize)]
struct HeartbeatReply {
    #[serde(default)]
    session: String,
    #[serde(default)]
    message: String,
    #[serde(default)]
    update: Option<UpdateNotice>,
}

pub fn heartbeat(version: &str, platform: &str) -> Result<Heartbeat, String> {
    let account = load();
    let body = serde_json::json!({ "version": version, "platform": platform });
    let token = if account.token.is_empty() {
        None
    } else {
        Some(account.token.as_str())
    };
    let raw = call(account.server(), "/api/tip/heartbeat", token, Some(&body)).map_err(|failure| {
        if failure.expired {
            forget_token();
        }
        failure.message
    })?;
    let reply: HeartbeatReply = parse(&raw).map_err(|failure| failure.message)?;
    if reply.session == "revoked" {
        forget_token();
    }
    Ok(Heartbeat {
        session: if reply.session.is_empty() {
            "anonymous".into()
        } else {
            reply.session
        },
        message: reply.message,
        update: reply.update.filter(|item| !item.version.is_empty() && item.path.starts_with('/')),
    })
}

pub fn server_url() -> String {
    load().server().to_string()
}

/// Deletes the account on the server, then forgets the session here.
#[tauri::command]
pub async fn cloud_delete_account(app: AppHandle, password: String) -> Result<AccountView, String> {
    blocking(move || {
        if password.is_empty() {
            return Err("请输入密码确认注销".to_string());
        }
        call_signed_in("/api/tip/me/delete", Some(&serde_json::json!({ "password": password })))?;
        let mut account = load();
        account.token.clear();
        account.email.clear();
        account.plan.clear();
        account.profile = None;
        account.avatar.clear();
        save(&account)?;
        crate::notes::close_all(&app);
        eprintln!("[tip] account deleted");
        Ok(account.view())
    })
    .await
}

/// One line in a feedback thread. `unseen` is an admin reply the user has not opened yet.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FeedbackMessage {
    pub id: String,
    pub role: String,
    pub body: String,
    pub created_at: String,
    #[serde(default)]
    pub unseen: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FeedbackItem {
    pub id: String,
    pub kind: String,
    pub status: String,
    pub created_at: String,
    #[serde(default)]
    pub updated_at: String,
    #[serde(default)]
    pub messages: Vec<FeedbackMessage>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FeedbackList {
    pub unread: i64,
    #[serde(default)]
    pub records: Vec<FeedbackItem>,
}

#[derive(Deserialize)]
struct UnreadReply {
    unread: i64,
}

fn feedback_kind(kind: &str) -> Result<&str, String> {
    match kind.trim() {
        "bug" => Ok("bug"),
        "request" => Ok("request"),
        _ => Err("请选择 Bug 反馈或需求反馈".to_string()),
    }
}

fn feedback_id(id: &str) -> Result<&str, String> {
    let id = id.trim();
    if id.is_empty() || !id.chars().all(|ch| ch.is_ascii_digit()) {
        return Err("找不到这条反馈".to_string());
    }
    Ok(id)
}

#[tauri::command]
pub async fn cloud_feedback_unread() -> Result<i64, String> {
    blocking(|| {
        let account = load();
        if account.token.is_empty() {
            return Ok(0);
        }
        let raw = call(account.server(), "/api/tip/feedback/unread", Some(&account.token), None).map_err(|failure| {
            if failure.expired {
                forget_token();
            }
            failure.message
        })?;
        Ok(parse::<UnreadReply>(&raw).map_err(|failure| failure.message)?.unread)
    })
    .await
}

#[tauri::command]
pub async fn cloud_feedback_list() -> Result<FeedbackList, String> {
    blocking(|| {
        let raw = call_signed_in("/api/tip/feedback", None)?;
        parse::<FeedbackList>(&raw).map_err(|failure| failure.message)
    })
    .await
}

#[tauri::command]
pub async fn cloud_feedback_seen() -> Result<(), String> {
    blocking(|| {
        call_signed_in("/api/tip/feedback/seen", Some(&serde_json::json!({})))?;
        Ok(())
    })
    .await
}

#[tauri::command]
pub async fn cloud_feedback_submit(kind: String, content: String) -> Result<FeedbackItem, String> {
    blocking(move || {
        let kind = feedback_kind(&kind)?.to_string();
        let content = content.trim().to_string();
        if content.is_empty() {
            return Err("请填写反馈内容".to_string());
        }
        let body = serde_json::json!({
            "kind": kind,
            "content": content,
            "version": env!("CARGO_PKG_VERSION"),
            "platform": std::env::consts::OS,
        });
        let raw = call_signed_in("/api/tip/feedback", Some(&body))?;
        parse::<FeedbackItem>(&raw).map_err(|failure| failure.message)
    })
    .await
}

#[tauri::command]
pub async fn cloud_feedback_follow(id: String, content: String) -> Result<FeedbackItem, String> {
    blocking(move || {
        let id = feedback_id(&id)?.to_string();
        let content = content.trim().to_string();
        if content.is_empty() {
            return Err("请填写反馈内容".to_string());
        }
        let path = format!("/api/tip/feedback/{id}/messages");
        let raw = call_signed_in(&path, Some(&serde_json::json!({ "content": content })))?;
        parse::<FeedbackItem>(&raw).map_err(|failure| failure.message)
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn envelope_errors_keep_the_chinese_message() {
        let expired = interpret(401, r#"{"code":401,"message":"登录已过期，请重新登录"}"#).unwrap_err();
        assert!(expired.expired);
        assert!(expired.message.contains("重新登录"));
        let password = interpret(401, r#"{"code":401,"message":"邮箱或密码不对"}"#).unwrap_err();
        assert!(!password.expired);
        assert_eq!(password.message, BAD_CREDENTIALS);
        let quota = interpret(200, r#"{"code":3001,"message":"今天的翻译额度用完了"}"#).unwrap_err();
        assert!(quota.quota && !quota.expired);
        let data = interpret(200, r#"{"code":0,"message":"ok","data":{"token":"abc"}}"#).unwrap();
        assert!(data.contains("abc"));
        assert_eq!(interpret(502, "<html>").unwrap_err().message, "Tip 服务器出错（HTTP 502）");
    }

    #[test]
    fn usage_reads_either_case_and_writes_camel_case() {
        let usage: Usage = serde_json::from_str(
            r#"{"email":"a@b.co","plan":"free","monthlyLimit":0,"usedMonth":0}"#,
        )
        .unwrap();
        assert_eq!(usage.used_month, 0);
        assert_eq!(usage.monthly_limit, 0);
        assert_eq!(usage.plan_expires_at, None);
        let pro: Usage = serde_json::from_str(
            r#"{"email":"a@b.co","plan":"pro","plan_expires_at":"2026-12-01T00:00:00Z","monthly_limit":100000,"used_month":12}"#,
        )
        .unwrap();
        assert_eq!(pro.used_month, 12);
        assert!(serde_json::to_string(&pro).unwrap().contains("\"planExpiresAt\":\"2026-12-01T00:00:00Z\""));
        let out = serde_json::to_string(&usage).unwrap();
        assert!(out.contains("\"monthlyLimit\":0"));
        assert!(out.contains("\"usedMonth\":0"));
    }

    #[test]
    fn view_hides_the_token_and_server_falls_back() {
        let account = Account {
            email: "a@b.co".into(),
            token: "secret-token".into(),
            ..Account::default()
        };
        let view = serde_json::to_string(&account.view()).unwrap();
        assert!(!view.contains("secret-token"));
        assert!(view.contains("\"signedIn\":true"));
        assert_eq!(account.server(), DEFAULT_SERVER);
        let custom = Account {
            server_url: "https://other.example".into(),
            ..Account::default()
        };
        assert_eq!(custom.server(), DEFAULT_SERVER);
    }

    #[test]
    fn sse_reader_splits_events() {
        let mut sse = SseReader::default();
        let mut events = Vec::new();
        for line in [
            ": keep-alive",
            "",
            "event: delta",
            "data: {\"text\":\"你\"}",
            "",
            "event: delta\r",
            "data:{\"text\":\"好\"}\r",
            "\r",
            "event: done",
            "data: {\"chars\":2}",
            "",
        ] {
            if let Some(event) = sse.line(line) {
                events.push(event);
            }
        }
        assert_eq!(
            events,
            [
                ("delta".to_string(), "{\"text\":\"你\"}".to_string()),
                ("delta".to_string(), "{\"text\":\"好\"}".to_string()),
                ("done".to_string(), "{\"chars\":2}".to_string()),
            ]
        );
    }

    #[test]
    fn stream_error_event_maps_like_a_status_error() {
        let failure = interpret(200, r#"{"error":"upstream_failed","message":"x"}"#).unwrap_err();
        assert!(failure.message.contains("暂时不可用"));
        let current = interpret(200, r#"{"code":3002,"message":"云翻译服务暂时不可用，稍后再试"}"#).unwrap_err();
        assert!(current.message.contains("暂时不可用"));
    }

    #[test]
    fn not_signed_in_is_a_local_miss() {
        // ACCOUNT_FILE is unset in tests, so load() returns an empty account.
        let request = TranslateRequest { text: "hi", source_lang: "auto", target_lang: "zh-CN" };
        assert!(matches!(translate(&request), Err(EngineError::Local(_))));
    }
}
