//! Encrypted sync for notes, todos, and the latest clipboard text.
//!
//! A new device imports the key file. Removing a device only drops it from the
//! account; the vault key stays, and notes, todos, and pictures are not
//! encrypted again. Local files stay the source of truth.

mod crypto;
mod keys;

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tauri::{AppHandle, Manager, Runtime};

use crypto::DeviceKeys;
use keys::Secrets;

const CLIP_MAX: usize = crypto::CLIP_MAX;

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncDevice {
    pub device_id: String,
    pub name: String,
    pub platform: String,
    pub this_device: bool,
    pub last_seen_at: String,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncStatus {
    pub signed_in: bool,
    pub pro: bool,
    pub ready: bool,
    pub needs_key: bool,
    pub key_exported: bool,
    pub generation: u32,
    pub this_device_id: String,
    pub devices: Vec<SyncDevice>,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Meta {
    notes_rev: u64,
    todos_rev: u64,
    clip_rev: u64,
    notes_dirty: bool,
    todos_dirty: bool,
    clip_hash: String,
    /// Vault generation the uploaded picture hashes belong to.
    #[serde(default)]
    blob_generation: u32,
    /// Ciphertext hashes already stored for this generation.
    #[serde(default)]
    blobs: Vec<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RemoteState {
    pro: bool,
    generation: u32,
    #[serde(default)]
    recovery_wrap: String,
    #[serde(default)]
    device_wrap: String,
    #[serde(default)]
    devices: Vec<RemoteDevice>,
    #[serde(default)]
    snapshots: Vec<RemoteBlob>,
    clip: Option<RemoteBlob>,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RemoteDevice {
    device_id: String,
    name: String,
    platform: String,
    ed25519_pub: String,
    #[serde(default)]
    last_seen_at: String,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RemoteBlob {
    collection: Option<String>,
    generation: u32,
    rev: u64,
    nonce: String,
    ciphertext: String,
    signature: String,
    device_id: String,
}

static LOOP_STARTED: AtomicBool = AtomicBool::new(false);
static WAKE: AtomicU64 = AtomicU64::new(0);

pub fn start<R: Runtime>(app: &AppHandle<R>) {
    if LOOP_STARTED.swap(true, Ordering::SeqCst) {
        return;
    }
    let app = app.clone();
    std::thread::spawn(move || {
        let mut ticks = 0u32;
        loop {
            std::thread::sleep(Duration::from_secs(2));
            let _ = watch_clipboard();
            let wake = WAKE.load(Ordering::SeqCst);
            ticks = ticks.wrapping_add(1);
            if wake != 0 || ticks % 10 == 0 {
                WAKE.store(0, Ordering::SeqCst);
                if let Err(err) = cycle(&app) {
                    eprintln!("[tip] sync: {err}");
                }
            }
        }
    });
}

/// Notes and todos call this with the app still in hand.
pub fn note_changed<R: Runtime>(app: &AppHandle<R>) {
    let mut meta = read_meta(app);
    meta.notes_dirty = true;
    let _ = write_meta(app, &meta);
    WAKE.fetch_add(1, Ordering::SeqCst);
}

/// Hash of the encrypted picture, or empty when this computer has no vault yet.
pub fn picture_hash<R: Runtime>(app: &AppHandle<R>, png: &[u8]) -> String {
    let Ok(secrets) = keys::load(app) else {
        return String::new();
    };
    let Ok(vault) = secrets.vault_key() else {
        return String::new();
    };
    crypto::seal_blob(&vault, png).map(|(hash, _)| hash).unwrap_or_default()
}

pub fn todo_changed<R: Runtime>(app: &AppHandle<R>) {
    let mut meta = read_meta(app);
    meta.todos_dirty = true;
    let _ = write_meta(app, &meta);
    WAKE.fetch_add(1, Ordering::SeqCst);
}

#[tauri::command]
pub fn sync_status(app: AppHandle) -> Result<SyncStatus, String> {
    // The account page only needs the device list. A full cycle also pulls
    // notes, todos, and pictures, which is why the list used to sit empty.
    if !crate::translate::cloud::signed_in() {
        return Ok(empty_status());
    }
    let secrets = keys::load(&app)?;
    let keys = secrets.device_keys()?;
    let state = posted_device(&secrets, &keys)?;
    Ok(view(&secrets, &state, state.pro))
}

#[tauri::command]
pub fn sync_export_key(app: AppHandle) -> Result<String, String> {
    let mut secrets = keys::load(&app)?;
    let recovery = secrets.recovery_key()?;
    let text = crypto::key_file(&recovery);
    #[cfg(windows)]
    let saved = download_key_file(&app, &text)?;
    #[cfg(not(windows))]
    let saved = text;
    secrets.key_exported = true;
    keys::save(&app, &secrets)?;
    Ok(saved)
}

#[cfg(windows)]
fn download_key_file(app: &AppHandle, text: &str) -> Result<String, String> {
    let dir = app
        .path()
        .download_dir()
        .or_else(|_| app.path().desktop_dir())
        .map_err(|err| format!("找不到下载目录：{err}"))?;
    std::fs::create_dir_all(&dir).map_err(|err| format!("无法创建下载目录：{err}"))?;
    let path = fresh_download(&dir);
    std::fs::write(&path, text).map_err(|err| format!("无法下载密钥文件：{err}"))?;
    Ok(path.to_string_lossy().to_string())
}

#[cfg(windows)]
fn fresh_download(dir: &std::path::Path) -> std::path::PathBuf {
    let direct = dir.join("tip-recovery-key.txt");
    if !direct.exists() {
        return direct;
    }
    for n in 2..1000 {
        let path = dir.join(format!("tip-recovery-key-{n}.txt"));
        if !path.exists() {
            return path;
        }
    }
    dir.join("tip-recovery-key.txt")
}

#[tauri::command]
pub fn sync_import_key(app: AppHandle, text: String) -> Result<SyncStatus, String> {
    let recovery = crypto::parse_key_file(&text)?;
    let mut secrets = keys::load(&app)?;
    let keys = secrets.device_keys()?;
    ensure_registered(&secrets, &keys)?;
    let state = fetch(&secrets.device_id)?;
    if !state.pro {
        return Err("隔空互联需要订阅版".into());
    }
    if state.generation == 0 || state.recovery_wrap.is_empty() {
        return Err("云端还没有密钥。先在已经同步过的电脑上打开账户页".into());
    }
    let wrap = crypto::unb64(&state.recovery_wrap)?;
    let vault = crypto::unwrap_recovery(&wrap, &recovery)?;
    let device_wrap = crypto::wrap_for_device(&vault, &keys.x25519_public());
    let body = serde_json::json!({ "deviceWrap": crypto::b64(&device_wrap) });
    crate::translate::cloud::call_sync("/api/tip/sync/enroll", Some(&body), &secrets.device_id)?;
    secrets.vault = crypto::b64(&vault);
    secrets.recovery = crypto::b64(&recovery);
    secrets.generation = state.generation;
    secrets.pending_vault.clear();
    secrets.pending_generation = 0;
    secrets.key_exported = true;
    keys::save(&app, &secrets)?;
    cycle(&app)
}

#[tauri::command]
pub fn sync_remove_device(app: AppHandle, device_id: String) -> Result<SyncStatus, String> {
    remove_other(&app, device_id.trim())?;
    cycle(&app)
}

fn cycle<R: Runtime>(app: &AppHandle<R>) -> Result<SyncStatus, String> {
    static GATE: Mutex<()> = Mutex::new(());
    let _gate = GATE.lock().unwrap_or_else(|err| err.into_inner());
    if !crate::translate::cloud::signed_in() {
        return Ok(empty_status());
    }
    let mut secrets = keys::load(app)?;
    let device = secrets.device_keys()?;
    ensure_registered(&secrets, &device)?;
    let mut state = fetch(&secrets.device_id)?;
    settle_pending(&mut secrets, state.generation);
    if state.generation > secrets.generation && !state.device_wrap.is_empty() && !secrets.x25519.is_empty() {
        let keys = secrets.device_keys()?;
        let opened = crypto::unwrap_device(&crypto::unb64(&state.device_wrap)?, &keys.x25519)?;
        secrets.vault = crypto::b64(&opened);
        secrets.generation = state.generation;
    }
    keys::save(app, &secrets)?;
    if !state.pro {
        return Ok(view(&secrets, &state, false));
    }
    if secrets.vault.is_empty() {
        if state.generation == 0 {
            bootstrap(app, &mut secrets, &device)?;
            state = fetch(&secrets.device_id)?;
        } else {
            return Ok(view(&secrets, &state, false));
        }
    }
    if secrets.generation == state.generation && !secrets.vault.is_empty() {
        pull_push(app, &secrets, &state)?;
        pull_clip(app, &secrets, &state)?;
        if state.clip.is_none() {
            let text = crate::clipboard::plain_text();
            if !text.is_empty() && text.len() <= CLIP_MAX {
                *pending_clip().lock().unwrap_or_else(|err| err.into_inner()) = Some(text);
            }
        }
        push_clip(app, &secrets)?;
        state = fetch(&secrets.device_id)?;
        keys::save(app, &secrets)?;
    }
    Ok(view(&secrets, &state, true))
}

fn empty_status() -> SyncStatus {
    SyncStatus {
        signed_in: false,
        pro: false,
        ready: false,
        needs_key: false,
        key_exported: false,
        generation: 0,
        this_device_id: String::new(),
        devices: Vec::new(),
    }
}

fn view(secrets: &Secrets, state: &RemoteState, pro: bool) -> SyncStatus {
    let ready = pro && !secrets.vault.is_empty() && secrets.generation == state.generation;
    SyncStatus {
        signed_in: true,
        pro,
        ready,
        needs_key: pro && secrets.vault.is_empty() && state.generation > 0,
        key_exported: secrets.key_exported,
        generation: state.generation,
        this_device_id: secrets.device_id.clone(),
        devices: state
            .devices
            .iter()
            .map(|device| SyncDevice {
                this_device: device.device_id == secrets.device_id,
                device_id: device.device_id.clone(),
                name: device.name.clone(),
                platform: device.platform.clone(),
                last_seen_at: device.last_seen_at.clone(),
            })
            .collect(),
    }
}

fn settle_pending(secrets: &mut Secrets, server_generation: u32) {
    if secrets.pending_generation == 0 || secrets.pending_vault.is_empty() {
        return;
    }
    if server_generation == secrets.pending_generation {
        secrets.vault = secrets.pending_vault.clone();
        secrets.generation = secrets.pending_generation;
    }
    secrets.pending_vault.clear();
    secrets.pending_generation = 0;
}

fn ensure_registered(secrets: &Secrets, keys: &DeviceKeys) -> Result<(), String> {
    posted_device(secrets, keys).map(|_| ())
}

fn posted_device(secrets: &Secrets, keys: &DeviceKeys) -> Result<RemoteState, String> {
    let body = serde_json::json!({
        "name": device_name(),
        "platform": std::env::consts::OS,
        "x25519Pub": crypto::b64(&keys.x25519_public()),
        "ed25519Pub": crypto::b64(&keys.ed25519_public()),
    });
    let value = crate::translate::cloud::call_sync("/api/tip/sync/device", Some(&body), &secrets.device_id)?;
    serde_json::from_value(value).map_err(|_| "同步数据格式不对".to_string())
}

fn fetch(device_id: &str) -> Result<RemoteState, String> {
    let value = crate::translate::cloud::call_sync("/api/tip/sync", None, device_id)?;
    serde_json::from_value(value).map_err(|_| "同步数据格式不对".to_string())
}

fn bootstrap<R: Runtime>(app: &AppHandle<R>, secrets: &mut Secrets, keys: &DeviceKeys) -> Result<(), String> {
    let vault = crypto::random_bytes::<32>();
    let recovery = crypto::random_bytes::<32>();
    let snapshots = vec![
        cipher_json(secrets, keys, &vault, 1, "notes", 1, &crate::notes::export_body())?,
        cipher_json(secrets, keys, &vault, 1, "todos", 1, &crate::todo::export_body(app))?,
    ];
    let body = serde_json::json!({
        "recoveryWrap": crypto::b64(&crypto::wrap_for_recovery(&vault, &recovery)),
        "deviceWrap": crypto::b64(&crypto::wrap_for_device(&vault, &keys.x25519_public())),
        "snapshots": snapshots,
    });
    crate::translate::cloud::call_sync("/api/tip/sync/bootstrap", Some(&body), &secrets.device_id)?;
    secrets.vault = crypto::b64(&vault);
    secrets.recovery = crypto::b64(&recovery);
    secrets.generation = 1;
    secrets.key_exported = false;
    keys::save(app, secrets)?;
    let mut meta = read_meta(app);
    meta.notes_rev = 1;
    meta.todos_rev = 1;
    meta.notes_dirty = false;
    meta.todos_dirty = false;
    write_meta(app, &meta)?;
    Ok(())
}

fn pull_push<R: Runtime>(app: &AppHandle<R>, secrets: &Secrets, state: &RemoteState) -> Result<(), String> {
    let vault = secrets.vault_key()?;
    let keys = secrets.device_keys()?;
    upload_known_pictures(app, secrets, &vault);
    let mut meta = read_meta(app);
    sync_collection(app, secrets, &keys, &vault, state, &mut meta, "notes")?;
    sync_collection(app, secrets, &keys, &vault, state, &mut meta, "todos")?;
    write_meta(app, &meta)?;
    if adopt_local_pictures(app, secrets, &vault) {
        let mut meta = read_meta(app);
        sync_collection(app, secrets, &keys, &vault, state, &mut meta, "notes")?;
        write_meta(app, &meta)?;
    }
    download_pictures(app, secrets, &vault);
    Ok(())
}

fn sync_collection<R: Runtime>(
    app: &AppHandle<R>,
    secrets: &Secrets,
    keys: &DeviceKeys,
    vault: &[u8; 32],
    state: &RemoteState,
    meta: &mut Meta,
    collection: &str,
) -> Result<(), String> {
    let (rev, dirty) = match collection {
        "notes" => (meta.notes_rev, meta.notes_dirty),
        _ => (meta.todos_rev, meta.todos_dirty),
    };
    let remote = state.snapshots.iter().find(|item| item.collection.as_deref() == Some(collection));
    let remote_rev = remote.map(|item| item.rev).unwrap_or(0);
    if !dirty && remote_rev <= rev {
        return Ok(());
    }
    let local = if collection == "notes" {
        crate::notes::export_body()
    } else {
        crate::todo::export_body(app)
    };
    let plain = if dirty && remote_rev > rev {
        let remote_plain = decrypt_blob(vault, collection, remote.unwrap(), state)?;
        if collection == "notes" {
            crypto::merge_notes(&local, &remote_plain)
        } else {
            crypto::merge_todos(&local, &remote_plain)
        }
    } else if !dirty && remote_rev > rev {
        decrypt_blob(vault, collection, remote.unwrap(), state)?
    } else {
        local.clone()
    };
    if !dirty && remote_rev > rev {
        apply_plain(app, collection, &plain)?;
        if collection == "notes" {
            meta.notes_rev = remote_rev;
            meta.notes_dirty = false;
        } else {
            meta.todos_rev = remote_rev;
            meta.todos_dirty = false;
        }
        return Ok(());
    }
    let next = remote_rev.max(rev) + 1;
    let item = cipher_json(secrets, keys, vault, secrets.generation, collection, next, &plain)?;
    let reply = crate::translate::cloud::call_sync("/api/tip/sync/snapshot", Some(&item), &secrets.device_id)?;
    let accepted = reply.get("accepted").and_then(|v| v.as_bool()).unwrap_or(false);
    if !accepted {
        return Ok(());
    }
    if plain != local {
        apply_plain(app, collection, &plain)?;
    }
    if collection == "notes" {
        meta.notes_rev = next;
        meta.notes_dirty = false;
        if let Err(err) = keep_pictures(secrets, &published_hashes(&plain)) {
            eprintln!("[tip] sync pictures: {err}");
        }
    } else {
        meta.todos_rev = next;
        meta.todos_dirty = false;
    }
    Ok(())
}

fn apply_plain<R: Runtime>(app: &AppHandle<R>, collection: &str, plain: &str) -> Result<(), String> {
    if collection == "notes" {
        crate::notes::replace_body(app, plain)
    } else {
        crate::todo::replace_body(app, plain)
    }
}

fn decrypt_blob(
    vault: &[u8; 32],
    collection: &str,
    blob: &RemoteBlob,
    state: &RemoteState,
) -> Result<String, String> {
    let nonce = fixed::<24>(&crypto::unb64(&blob.nonce)?)?;
    let cipher = crypto::unb64(&blob.ciphertext)?;
    let signature = crypto::unb64(&blob.signature)?;
    let device = state
        .devices
        .iter()
        .find(|device| device.device_id == blob.device_id)
        .ok_or("密文来自一台已经移除的设备")?;
    let public = fixed::<32>(&crypto::unb64(&device.ed25519_pub)?)?;
    let message = crypto::signing_bytes(collection, blob.generation, blob.rev, &blob.device_id, &nonce, &cipher);
    if !crypto::verify(&public, &message, &signature) {
        return Err("密文签名对不上这台设备".into());
    }
    let plain = crypto::decrypt_record(vault, collection, blob.generation, blob.rev, &nonce, &cipher)?;
    String::from_utf8(plain).map_err(|_| "同步内容不是文本".to_string())
}

fn cipher_json(
    secrets: &Secrets,
    keys: &DeviceKeys,
    vault: &[u8; 32],
    generation: u32,
    collection: &str,
    rev: u64,
    plain: &str,
) -> Result<serde_json::Value, String> {
    let (nonce, cipher) = crypto::encrypt_record(vault, collection, generation, rev, plain.as_bytes())?;
    let message = crypto::signing_bytes(collection, generation, rev, &secrets.device_id, &nonce, &cipher);
    let signature = crypto::sign(&keys.ed25519, &message);
    Ok(serde_json::json!({
        "collection": collection,
        "generation": generation,
        "rev": rev,
        "nonce": crypto::b64(&nonce),
        "ciphertext": crypto::b64(&cipher),
        "signature": crypto::b64(&signature),
    }))
}

fn push_clip<R: Runtime>(app: &AppHandle<R>, secrets: &Secrets) -> Result<(), String> {
    let Some(text) = take_pending_clip() else {
        return Ok(());
    };
    if text.len() > CLIP_MAX {
        return Ok(());
    }
    let vault = secrets.vault_key()?;
    let keys = secrets.device_keys()?;
    let rev = unix_millis();
    let item = cipher_json(secrets, &keys, &vault, secrets.generation, "clip", rev, &text)?;
    let reply = crate::translate::cloud::call_sync("/api/tip/sync/clip", Some(&item), &secrets.device_id)?;
    if reply.get("accepted").and_then(|v| v.as_bool()).unwrap_or(false) {
        let mut meta = read_meta(app);
        meta.clip_rev = rev;
        meta.clip_hash = hash_text(&text);
        write_meta(app, &meta)?;
        remember_applied(&text);
    }
    Ok(())
}

fn pull_clip<R: Runtime>(app: &AppHandle<R>, secrets: &Secrets, state: &RemoteState) -> Result<(), String> {
    let Some(blob) = state.clip.as_ref() else {
        return Ok(());
    };
    let mut meta = read_meta(app);
    if blob.rev <= meta.clip_rev || blob.device_id == secrets.device_id {
        return Ok(());
    }
    let vault = secrets.vault_key()?;
    let text = decrypt_blob(&vault, "clip", blob, state)?;
    if text.len() > CLIP_MAX || text.is_empty() {
        return Ok(());
    }
    remember_applied(&text);
    meta.clip_rev = blob.rev;
    meta.clip_hash = hash_text(&text);
    write_meta(app, &meta)?;
    let _ = crate::clipboard::write_text(&text);
    Ok(())
}

fn published_hashes(plain: &str) -> Vec<String> {
    crate::notes::parse(plain)
        .into_iter()
        .filter(|note| note.deleted_at == 0 && note.image_hash.len() == 64)
        .map(|note| note.image_hash)
        .collect()
}

fn refresh_blob_generation<R: Runtime>(app: &AppHandle<R>, generation: u32) {
    let mut meta = read_meta(app);
    if meta.blob_generation != generation {
        meta.blobs.clear();
        meta.blob_generation = generation;
        let _ = write_meta(app, &meta);
    }
}

fn remember_blob<R: Runtime>(app: &AppHandle<R>, generation: u32, hash: &str) {
    let mut meta = read_meta(app);
    if meta.blob_generation != generation {
        meta.blobs.clear();
        meta.blob_generation = generation;
    }
    if meta.blobs.len() > 4000 {
        meta.blobs.clear();
    }
    if !meta.blobs.iter().any(|item| item == hash) {
        meta.blobs.push(hash.to_string());
    }
    let _ = write_meta(app, &meta);
}

fn blob_is_known<R: Runtime>(app: &AppHandle<R>, hash: &str) -> bool {
    read_meta(app).blobs.iter().any(|item| item == hash)
}

fn put_picture(secrets: &Secrets, hash: &str, bytes: &[u8]) -> Result<(), String> {
    crate::translate::cloud::put_sync_blob(&secrets.device_id, hash, bytes)
}

fn keep_pictures(secrets: &Secrets, hashes: &[String]) -> Result<(), String> {
    let body = serde_json::json!({ "hashes": hashes });
    crate::translate::cloud::call_sync("/api/tip/sync/blobs/keep", Some(&body), &secrets.device_id).map(|_| ())
}

/// Pictures whose hash is already in the note. Upload any the server does not have yet.
fn upload_known_pictures<R: Runtime>(app: &AppHandle<R>, secrets: &Secrets, vault: &[u8; 32]) {
    refresh_blob_generation(app, secrets.generation);
    for picture in crate::notes::pictures() {
        if picture.deleted || picture.hash.len() != 64 || picture.name.is_empty() {
            continue;
        }
        if blob_is_known(app, &picture.hash) {
            continue;
        }
        let Some(png) = crate::notes::read_picture(app, &picture.name) else {
            continue;
        };
        let Ok((hash, stored)) = crypto::seal_blob(vault, &png) else {
            continue;
        };
        if hash != picture.hash {
            continue;
        }
        if let Err(err) = put_picture(secrets, &hash, &stored) {
            eprintln!("[tip] sync pictures: {err}");
            continue;
        }
        remember_blob(app, secrets.generation, &hash);
    }
}

/// A picture saved before it had a hash. Seal it, upload it, and stamp the note.
fn adopt_local_pictures<R: Runtime>(app: &AppHandle<R>, secrets: &Secrets, vault: &[u8; 32]) -> bool {
    let mut changed = false;
    for picture in crate::notes::pictures() {
        if picture.deleted || !picture.hash.is_empty() || picture.name.is_empty() {
            continue;
        }
        let Some(png) = crate::notes::read_picture(app, &picture.name) else {
            continue;
        };
        if png.len() > crypto::BLOB_MAX {
            eprintln!("[tip] sync pictures: 便利贴超过 8MB，只留在这台电脑");
            continue;
        }
        let Ok((hash, stored)) = crypto::seal_blob(vault, &png) else {
            continue;
        };
        if let Err(err) = put_picture(secrets, &hash, &stored) {
            eprintln!("[tip] sync pictures: {err}");
            continue;
        }
        remember_blob(app, secrets.generation, &hash);
        if crate::notes::assign_image_hash(app, &picture.id, &hash) {
            changed = true;
        }
    }
    changed
}

fn download_pictures<R: Runtime>(app: &AppHandle<R>, secrets: &Secrets, vault: &[u8; 32]) {
    for picture in crate::notes::pictures() {
        if picture.deleted || picture.hash.len() != 64 || picture.name.is_empty() {
            continue;
        }
        if let Some(png) = crate::notes::read_picture(app, &picture.name) {
            if crypto::seal_blob(vault, &png).ok().map(|(hash, _)| hash) == Some(picture.hash.clone()) {
                continue;
            }
        }
        let stored = match crate::translate::cloud::get_sync_blob(&secrets.device_id, &picture.hash) {
            Ok(stored) => stored,
            Err(err) => {
                eprintln!("[tip] sync pictures: {err}");
                continue;
            }
        };
        let Ok(png) = crypto::open_blob(vault, &stored) else {
            eprintln!("[tip] sync pictures: 解不开便利贴");
            continue;
        };
        if let Err(err) = crate::notes::write_picture(app, &picture.id, &picture.name, &png) {
            eprintln!("[tip] sync pictures: {err}");
        }
    }
}

/// Drop another device. The vault key and the ciphertext stay as they are.
fn remove_other<R: Runtime>(app: &AppHandle<R>, remove_id: &str) -> Result<(), String> {
    let secrets = keys::load(app)?;
    if secrets.vault.is_empty() {
        return Err("这台电脑还不能移除其他设备".into());
    }
    if remove_id == secrets.device_id {
        return Err("不能从这台电脑上移除它自己".into());
    }
    let state = fetch(&secrets.device_id)?;
    if !state.pro {
        return Err("隔空互联需要订阅版".into());
    }
    if !state.devices.iter().any(|device| device.device_id == remove_id) {
        return Err("这台设备已经不在列表里".into());
    }
    let body = serde_json::json!({ "removeId": remove_id });
    crate::translate::cloud::call_sync("/api/tip/sync/remove", Some(&body), &secrets.device_id)?;
    Ok(())
}

fn watch_clipboard() -> Result<(), String> {
    let token = crate::clipboard::change_token();
    static LAST: AtomicU64 = AtomicU64::new(u64::MAX);
    if LAST.load(Ordering::SeqCst) == u64::MAX {
        LAST.store(token, Ordering::SeqCst);
        return Ok(());
    }
    let previous = LAST.swap(token, Ordering::SeqCst);
    if previous == token {
        return Ok(());
    }
    let text = crate::clipboard::plain_text();
    if text.is_empty() || text.len() > CLIP_MAX || text == applied_text() {
        return Ok(());
    }
    *pending_clip().lock().unwrap_or_else(|err| err.into_inner()) = Some(text);
    WAKE.fetch_add(1, Ordering::SeqCst);
    Ok(())
}

fn pending_clip() -> &'static Mutex<Option<String>> {
    static PENDING: std::sync::OnceLock<Mutex<Option<String>>> = std::sync::OnceLock::new();
    PENDING.get_or_init(|| Mutex::new(None))
}

fn take_pending_clip() -> Option<String> {
    pending_clip().lock().unwrap_or_else(|err| err.into_inner()).take()
}

fn applied_slot() -> &'static Mutex<String> {
    static APPLIED: std::sync::OnceLock<Mutex<String>> = std::sync::OnceLock::new();
    APPLIED.get_or_init(|| Mutex::new(String::new()))
}

fn applied_text() -> String {
    applied_slot().lock().unwrap_or_else(|err| err.into_inner()).clone()
}

fn remember_applied(text: &str) {
    *applied_slot().lock().unwrap_or_else(|err| err.into_inner()) = text.to_string();
}

fn hash_text(text: &str) -> String {
    crypto::b64(&Sha256::digest(text.as_bytes()))
}

fn unix_millis() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

fn device_name() -> String {
    let raw = std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .unwrap_or_else(|_| "这台电脑".into());
    let name: String = raw.chars().filter(|ch| ch.is_ascii() || !ch.is_control()).take(64).collect();
    if name.trim().is_empty() { "这台电脑".into() } else { name }
}

fn fixed<const N: usize>(raw: &[u8]) -> Result<[u8; N], String> {
    raw.try_into().map_err(|_| "同步数据长度不对".to_string())
}

fn read_meta<R: Runtime>(app: &AppHandle<R>) -> Meta {
    let Some(path) = meta_file(app) else {
        return Meta::default();
    };
    std::fs::read_to_string(path).ok().and_then(|body| serde_json::from_str(&body).ok()).unwrap_or_default()
}

fn write_meta<R: Runtime>(app: &AppHandle<R>, meta: &Meta) -> Result<(), String> {
    let Some(path) = meta_file(app) else {
        return Ok(());
    };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let body = serde_json::to_string(meta).unwrap_or_else(|_| "{}".into());
    std::fs::write(path, body).map_err(|err| format!("无法记录同步进度：{err}"))
}

fn meta_file<R: Runtime>(app: &AppHandle<R>) -> Option<std::path::PathBuf> {
    app.path().app_config_dir().ok().map(|dir| dir.join("sync-state.json"))
}
