//! End-to-end primitives for notes, todos, and the latest clipboard.
//!
//! The vault key never leaves a device except inside a wrap. The server stores
//! the wrap and the ciphertext and has no key to open either. The byte layout
//! matches `tip_sync.signing_bytes` on the server.

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use ed25519_dalek::{Signer, SigningKey, Verifier, VerifyingKey};
use hkdf::Hkdf;
use rand::rngs::OsRng;
use rand::RngCore;
use sha2::{Digest, Sha256};
use x25519_dalek::{PublicKey, StaticSecret};
use zeroize::Zeroize;

pub const CLIP_MAX: usize = 256 * 1024;
/// Plain PNG limit. The stored blob is this plus a 24-byte nonce and a 16-byte tag.
pub const BLOB_MAX: usize = 8 * 1024 * 1024;

const RECORD_AD: &[u8] = b"tip/vault-key/v1";

#[derive(Clone)]
pub struct DeviceKeys {
    pub x25519: StaticSecret,
    pub ed25519: SigningKey,
}

impl DeviceKeys {
    pub fn generate() -> Self {
        let mut x = [0u8; 32];
        let mut e = [0u8; 32];
        OsRng.fill_bytes(&mut x);
        OsRng.fill_bytes(&mut e);
        let keys = Self {
            x25519: StaticSecret::from(x),
            ed25519: SigningKey::from_bytes(&e),
        };
        x.zeroize();
        e.zeroize();
        keys
    }

    pub fn from_bytes(x25519: &[u8; 32], ed25519: &[u8; 32]) -> Self {
        Self {
            x25519: StaticSecret::from(*x25519),
            ed25519: SigningKey::from_bytes(ed25519),
        }
    }

    pub fn x25519_public(&self) -> [u8; 32] {
        PublicKey::from(&self.x25519).to_bytes()
    }

    pub fn ed25519_public(&self) -> [u8; 32] {
        self.ed25519.verifying_key().to_bytes()
    }
}

pub fn random_bytes<const N: usize>() -> [u8; N] {
    let mut out = [0u8; N];
    OsRng.fill_bytes(&mut out);
    out
}

pub fn b64(raw: &[u8]) -> String {
    STANDARD.encode(raw)
}

pub fn unb64(value: &str) -> Result<Vec<u8>, String> {
    STANDARD.decode(value.trim()).map_err(|_| "密钥数据格式不对".to_string())
}

/// Bytes the server checks with the device's Ed25519 public key.
pub fn signing_bytes(
    collection: &str,
    generation: u32,
    rev: u64,
    device_id: &str,
    nonce: &[u8],
    ciphertext: &[u8],
) -> Vec<u8> {
    let mut out = Vec::with_capacity(64 + ciphertext.len());
    out.extend_from_slice(b"tip-sync-v1\n");
    out.extend_from_slice(collection.as_bytes());
    out.push(b'\n');
    out.extend_from_slice(generation.to_string().as_bytes());
    out.push(b'\n');
    out.extend_from_slice(rev.to_string().as_bytes());
    out.push(b'\n');
    out.extend_from_slice(device_id.as_bytes());
    out.push(b'\n');
    out.extend_from_slice(nonce);
    out.extend_from_slice(ciphertext);
    out
}

pub fn sign(key: &SigningKey, message: &[u8]) -> [u8; 64] {
    key.sign(message).to_bytes()
}

pub fn verify(public: &[u8; 32], message: &[u8], signature: &[u8]) -> bool {
    let Ok(key) = VerifyingKey::from_bytes(public) else {
        return false;
    };
    let Ok(signature) = signature.try_into() else {
        return false;
    };
    key.verify(message, &ed25519_dalek::Signature::from_bytes(signature)).is_ok()
}

fn collection_key(vault: &[u8; 32], collection: &str) -> [u8; 32] {
    let mut info = b"tip/v1/".to_vec();
    info.extend_from_slice(collection.as_bytes());
    hkdf_32(vault, b"tip-sync-v1", &info)
}

fn hkdf_32(ikm: &[u8], salt: &[u8], info: &[u8]) -> [u8; 32] {
    let mut out = [0u8; 32];
    Hkdf::<Sha256>::new(Some(salt), ikm)
        .expand(info, &mut out)
        .expect("32-byte HKDF output fits");
    out
}

fn seal(key: &[u8; 32], nonce: &[u8; 24], plain: &[u8], aad: &[u8]) -> Result<Vec<u8>, String> {
    XChaCha20Poly1305::new(key.into())
        .encrypt(XNonce::from_slice(nonce), Payload { msg: plain, aad })
        .map_err(|_| "加密失败".to_string())
}

fn open(key: &[u8; 32], nonce: &[u8; 24], cipher: &[u8], aad: &[u8]) -> Result<Vec<u8>, String> {
    XChaCha20Poly1305::new(key.into())
        .decrypt(XNonce::from_slice(nonce), Payload { msg: cipher, aad })
        .map_err(|_| "解不开这份密文".to_string())
}

pub fn encrypt_record(
    vault: &[u8; 32],
    collection: &str,
    generation: u32,
    rev: u64,
    plain: &[u8],
) -> Result<([u8; 24], Vec<u8>), String> {
    let mut key = collection_key(vault, collection);
    let nonce = random_bytes::<24>();
    let aad = record_aad(collection, generation, rev);
    let cipher = seal(&key, &nonce, plain, &aad);
    key.zeroize();
    cipher.map(|cipher| (nonce, cipher))
}

pub fn decrypt_record(
    vault: &[u8; 32],
    collection: &str,
    generation: u32,
    rev: u64,
    nonce: &[u8; 24],
    cipher: &[u8],
) -> Result<Vec<u8>, String> {
    let mut key = collection_key(vault, collection);
    let aad = record_aad(collection, generation, rev);
    let plain = open(&key, nonce, cipher, &aad);
    key.zeroize();
    plain
}

fn record_aad(collection: &str, generation: u32, rev: u64) -> Vec<u8> {
    format!("tip/record/v1\n{collection}\n{generation}\n{rev}").into_bytes()
}

/// Encrypt a picture with the vault key. The same picture and the same vault
/// always produce the same bytes, so the object name is the hash of those bytes.
pub fn seal_blob(vault: &[u8; 32], plain: &[u8]) -> Result<(String, Vec<u8>), String> {
    if plain.is_empty() || plain.len() > BLOB_MAX {
        return Err("图片太大或是空的".into());
    }
    let mut key = collection_key(vault, "blob");
    let nonce = blob_nonce(&key, plain);
    let cipher = seal(&key, &nonce, plain, b"tip/blob/v1");
    key.zeroize();
    let cipher = cipher?;
    let mut stored = Vec::with_capacity(24 + cipher.len());
    stored.extend_from_slice(&nonce);
    stored.extend_from_slice(&cipher);
    Ok((sha256_hex(&stored), stored))
}

pub fn open_blob(vault: &[u8; 32], stored: &[u8]) -> Result<Vec<u8>, String> {
    if stored.len() < 24 + 16 || stored.len() > BLOB_MAX + 40 {
        return Err("图片密文对不上".into());
    }
    let mut nonce = [0u8; 24];
    nonce.copy_from_slice(&stored[..24]);
    let mut key = collection_key(vault, "blob");
    let plain = open(&key, &nonce, &stored[24..], b"tip/blob/v1");
    key.zeroize();
    plain
}

fn blob_nonce(key: &[u8; 32], plain: &[u8]) -> [u8; 24] {
    let mut hasher = Sha256::new();
    hasher.update(b"tip/blob-nonce/v1");
    hasher.update(key);
    hasher.update(plain);
    let digest = hasher.finalize();
    let mut nonce = [0u8; 24];
    nonce.copy_from_slice(&digest[..24]);
    nonce
}

fn sha256_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for byte in digest {
        out.push(HEX[(byte >> 4) as usize] as char);
        out.push(HEX[(byte & 0xf) as usize] as char);
    }
    out
}

/// Anonymous wrap of the vault key to a device's X25519 public key.
pub fn wrap_for_device(vault: &[u8; 32], device_public: &[u8; 32]) -> Vec<u8> {
    let ephemeral = StaticSecret::random_from_rng(OsRng);
    let eph_pub = PublicKey::from(&ephemeral);
    let shared = ephemeral.diffie_hellman(&PublicKey::from(*device_public));
    let mut salt = [0u8; 64];
    salt[..32].copy_from_slice(eph_pub.as_bytes());
    salt[32..].copy_from_slice(device_public);
    let mut key = hkdf_32(shared.as_bytes(), &salt, b"tip/wrap/v1");
    let nonce = random_bytes::<24>();
    let cipher = seal(&key, &nonce, vault, RECORD_AD).expect("vault wrap");
    key.zeroize();
    let mut out = Vec::with_capacity(105);
    out.push(1);
    out.extend_from_slice(eph_pub.as_bytes());
    out.extend_from_slice(&nonce);
    out.extend_from_slice(&cipher);
    out
}

pub fn unwrap_device(wrap: &[u8], secret: &StaticSecret) -> Result<[u8; 32], String> {
    if wrap.len() != 105 || wrap[0] != 1 {
        return Err("设备密钥包裹格式不对".into());
    }
    let eph_pub = PublicKey::from(<[u8; 32]>::try_from(&wrap[1..33]).unwrap());
    let nonce = <[u8; 24]>::try_from(&wrap[33..57]).unwrap();
    let public = PublicKey::from(secret);
    let shared = secret.diffie_hellman(&eph_pub);
    let mut salt = [0u8; 64];
    salt[..32].copy_from_slice(eph_pub.as_bytes());
    salt[32..].copy_from_slice(public.as_bytes());
    let mut key = hkdf_32(shared.as_bytes(), &salt, b"tip/wrap/v1");
    let plain = open(&key, &nonce, &wrap[57..], RECORD_AD)?;
    key.zeroize();
    plain.try_into().map_err(|_| "保险库密钥长度不对".to_string())
}

pub fn wrap_for_recovery(vault: &[u8; 32], recovery: &[u8; 32]) -> Vec<u8> {
    let mut key = hkdf_32(recovery, b"tip-recovery-v1", b"tip/vault-wrap");
    let nonce = random_bytes::<24>();
    let cipher = seal(&key, &nonce, vault, RECORD_AD).expect("recovery wrap");
    key.zeroize();
    let mut out = Vec::with_capacity(73);
    out.push(1);
    out.extend_from_slice(&nonce);
    out.extend_from_slice(&cipher);
    out
}

pub fn unwrap_recovery(wrap: &[u8], recovery: &[u8; 32]) -> Result<[u8; 32], String> {
    if wrap.len() != 73 || wrap[0] != 1 {
        return Err("恢复码包裹格式不对".into());
    }
    let nonce = <[u8; 24]>::try_from(&wrap[1..25]).unwrap();
    let mut key = hkdf_32(recovery, b"tip-recovery-v1", b"tip/vault-wrap");
    let plain = open(&key, &nonce, &wrap[25..], RECORD_AD)?;
    key.zeroize();
    plain.try_into().map_err(|_| "保险库密钥长度不对".to_string())
}

pub fn key_file(recovery: &[u8; 32]) -> String {
    format!(
        "Tip 密钥文件\n这是打开云端便签、待办和最近一次剪贴板的备用钥匙。请单独存放。没有已登录的电脑、也没有这个文件时，数据无法恢复。\nversion: 1\nkey: {}\n",
        b64(recovery)
    )
}

pub fn parse_key_file(text: &str) -> Result<[u8; 32], String> {
    let line = text
        .lines()
        .find_map(|line| line.trim().strip_prefix("key:"))
        .ok_or("这不是 Tip 密钥文件")?;
    let raw = unb64(line)?;
    raw.try_into().map_err(|_| "密钥文件里的钥匙长度不对".to_string())
}

pub fn merge_notes(local: &str, remote: &str) -> String {
    let local_items: Vec<serde_json::Value> = serde_json::from_str(local).unwrap_or_default();
    let remote_items: Vec<serde_json::Value> = serde_json::from_str(remote).unwrap_or_default();
    let merged = merge_notes_by_id(&local_items, &remote_items);
    serde_json::to_string(&merged).unwrap_or_else(|_| local.to_string())
}

pub fn merge_todos(local: &str, remote: &str) -> String {
    let mut local_value: serde_json::Value = serde_json::from_str(local).unwrap_or(serde_json::json!({}));
    let remote_value: serde_json::Value = serde_json::from_str(remote).unwrap_or(serde_json::json!({}));
    if let (Some(local_items), Some(remote_items)) = (
        local_value.get("items").and_then(|v| v.as_array()).cloned(),
        remote_value.get("items").and_then(|v| v.as_array()),
    ) {
        local_value["items"] = serde_json::Value::Array(merge_by_id(&local_items, remote_items));
    }
    if let (Some(local_projects), Some(remote_projects)) = (
        local_value.get("projects").and_then(|v| v.as_array()).cloned(),
        remote_value.get("projects").and_then(|v| v.as_array()),
    ) {
        let mut names: Vec<String> = Vec::new();
        let mut merged = Vec::new();
        for item in local_projects.iter().chain(remote_projects.iter()) {
            let name = item.get("name").and_then(|v| v.as_str()).unwrap_or("").to_string();
            if name.is_empty() || names.iter().any(|have| have == &name) {
                continue;
            }
            names.push(name.clone());
            let local_item = local_projects
                .iter()
                .find(|local| local.get("name").and_then(|v| v.as_str()) == Some(name.as_str()));
            let remote_item = remote_projects
                .iter()
                .find(|remote| remote.get("name").and_then(|v| v.as_str()) == Some(name.as_str()));
            merged.push(match (local_item, remote_item) {
                (Some(local), Some(remote)) => prefer(local, remote).clone(),
                (Some(local), None) => local.clone(),
                (None, Some(remote)) => remote.clone(),
                (None, None) => item.clone(),
            });
        }
        local_value["projects"] = serde_json::Value::Array(merged);
    }
    match (local_value.get("prefs").cloned(), remote_value.get("prefs")) {
        (Some(local_prefs), Some(remote_prefs)) if clock(remote_prefs) > clock(&local_prefs) => {
            local_value["prefs"] = remote_prefs.clone();
        }
        (None, Some(remote_prefs)) => local_value["prefs"] = remote_prefs.clone(),
        _ => {}
    }
    serde_json::to_string(&local_value).unwrap_or_else(|_| local.to_string())
}

/// Text, colour, pin, picture, and position each keep the newer edit.
/// A newer delete stays deleted so the other device cannot put it back.
const NOTE_PARTS: &[(&str, &[&str])] = &[
    ("textAt", &["text"]),
    ("colorAt", &["color"]),
    ("pinAt", &["pinned"]),
    ("imageAt", &["image", "imageHash"]),
    ("frameAt", &["x", "y", "width", "height"]),
];

fn merge_notes_by_id(local: &[serde_json::Value], remote: &[serde_json::Value]) -> Vec<serde_json::Value> {
    let mut out = Vec::new();
    let mut seen = Vec::new();
    for item in local.iter().chain(remote.iter()) {
        let id = item.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string();
        if id.is_empty() || seen.iter().any(|have: &String| have == &id) {
            continue;
        }
        seen.push(id.clone());
        let local_item = local.iter().find(|item| item.get("id").and_then(|v| v.as_str()) == Some(id.as_str()));
        let remote_item = remote.iter().find(|item| item.get("id").and_then(|v| v.as_str()) == Some(id.as_str()));
        out.push(match (local_item, remote_item) {
            (Some(local), Some(remote)) => merge_note(local, remote),
            (Some(local), None) => local.clone(),
            (None, Some(remote)) => remote.clone(),
            (None, None) => item.clone(),
        });
    }
    out
}

fn merge_note(local: &serde_json::Value, remote: &serde_json::Value) -> serde_json::Value {
    let mut out = local.clone();
    overlay_note(&mut out, remote);
    let deleted = clock_key(local, "deletedAt").max(clock_key(remote, "deletedAt"));
    let wrote = NOTE_PARTS.iter().map(|(key, _)| clock_key(&out, key)).max().unwrap_or(0);
    if let Some(obj) = out.as_object_mut() {
        if deleted > wrote {
            obj.insert("deletedAt".into(), serde_json::json!(deleted));
        } else if obj.contains_key("deletedAt") {
            obj.insert("deletedAt".into(), serde_json::json!(0));
        }
        let updated = wrote.max(deleted);
        if updated > 0 {
            obj.insert("updatedAt".into(), serde_json::json!(updated));
        }
    }
    out
}

fn overlay_note(out: &mut serde_json::Value, src: &serde_json::Value) {
    let Some(obj) = out.as_object_mut() else {
        return;
    };
    for (clock_name, fields) in NOTE_PARTS {
        let src_at = clock_key(src, clock_name);
        let dst_at = obj.get(*clock_name).and_then(|v| v.as_u64()).unwrap_or(0);
        if src_at > dst_at {
            for field in *fields {
                if let Some(value) = src.get(*field) {
                    obj.insert((*field).to_string(), value.clone());
                }
            }
            obj.insert((*clock_name).to_string(), serde_json::json!(src_at));
        }
    }
}

fn clock_key(value: &serde_json::Value, key: &str) -> u64 {
    value.get(key).and_then(|v| v.as_u64()).unwrap_or(0)
}

/// The newer `updatedAt` wins. Equal clocks keep the local copy.
/// A delete is an item whose `updatedAt` moved when `deletedAt` was set.
fn merge_by_id(local: &[serde_json::Value], remote: &[serde_json::Value]) -> Vec<serde_json::Value> {
    let mut out = Vec::new();
    let mut seen = Vec::new();
    for item in local.iter().chain(remote.iter()) {
        let id = item.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string();
        if id.is_empty() || seen.iter().any(|have: &String| have == &id) {
            continue;
        }
        seen.push(id.clone());
        let local_item = local.iter().find(|item| item.get("id").and_then(|v| v.as_str()) == Some(id.as_str()));
        let remote_item = remote.iter().find(|item| item.get("id").and_then(|v| v.as_str()) == Some(id.as_str()));
        out.push(match (local_item, remote_item) {
            (Some(local), Some(remote)) => prefer(local, remote).clone(),
            (Some(local), None) => local.clone(),
            (None, Some(remote)) => remote.clone(),
            (None, None) => item.clone(),
        });
    }
    out
}

fn clock(value: &serde_json::Value) -> u64 {
    clock_key(value, "updatedAt")
}

fn prefer<'a>(local: &'a serde_json::Value, remote: &'a serde_json::Value) -> &'a serde_json::Value {
    if clock(remote) > clock(local) { remote } else { local }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn device_wrap_round_trips_and_hides_the_vault() {
        let device = DeviceKeys::generate();
        let vault = random_bytes::<32>();
        let wrap = wrap_for_device(&vault, &device.x25519_public());
        assert!(!wrap.windows(32).any(|window| window == vault));
        assert_eq!(unwrap_device(&wrap, &device.x25519).unwrap(), vault);
    }

    #[test]
    fn recovery_file_opens_the_new_vault_after_rotation() {
        let recovery = random_bytes::<32>();
        let first = random_bytes::<32>();
        let second = random_bytes::<32>();
        let file = key_file(&recovery);
        assert_eq!(parse_key_file(&file).unwrap(), recovery);
        let wrap = wrap_for_recovery(&second, &recovery);
        assert_ne!(unwrap_recovery(&wrap_for_recovery(&first, &recovery), &recovery).unwrap(), second);
        assert_eq!(unwrap_recovery(&wrap, &recovery).unwrap(), second);
    }

    #[test]
    fn a_record_does_not_open_under_another_revision() {
        let vault = random_bytes::<32>();
        let (nonce, cipher) = encrypt_record(&vault, "notes", 1, 4, b"[]").unwrap();
        assert_eq!(decrypt_record(&vault, "notes", 1, 4, &nonce, &cipher).unwrap(), b"[]");
        assert!(decrypt_record(&vault, "notes", 1, 5, &nonce, &cipher).is_err());
        let keys = DeviceKeys::generate();
        let message = signing_bytes("notes", 1, 4, "device", &nonce, &cipher);
        let signature = sign(&keys.ed25519, &message);
        assert!(verify(&keys.ed25519_public(), &message, &signature));
        let mut tampered = cipher.clone();
        tampered[0] ^= 1;
        let forged = signing_bytes("notes", 1, 4, "device", &nonce, &tampered);
        assert!(!verify(&keys.ed25519_public(), &forged, &signature));
    }

    #[test]
    fn merge_keeps_local_edits_and_adds_remote_items() {
        let local = r#"[{"id":"a","text":"mine"},{"id":"b","text":"local"}]"#;
        let remote = r#"[{"id":"a","text":"theirs"},{"id":"c","text":"new"}]"#;
        let merged: Vec<serde_json::Value> = serde_json::from_str(&merge_notes(local, remote)).unwrap();
        assert_eq!(merged.len(), 3);
        assert_eq!(merged[0]["text"], "mine");
        assert_eq!(merged[2]["text"], "new");
    }

    #[test]
    fn newer_note_text_does_not_move_the_other_side() {
        let local = r#"[{"id":"a","text":"mine","textAt":1,"x":10,"frameAt":5}]"#;
        let remote = r#"[{"id":"a","text":"theirs","textAt":2,"x":99,"frameAt":4}]"#;
        let merged: Vec<serde_json::Value> = serde_json::from_str(&merge_notes(local, remote)).unwrap();
        assert_eq!(merged[0]["text"], "theirs");
        assert_eq!(merged[0]["x"], 10);
    }

    #[test]
    fn the_newer_picture_keeps_its_hash() {
        let local = r#"[{"id":"a","image":"a.png","imageHash":"aa","imageAt":1,"text":"mine","textAt":5}]"#;
        let remote = r#"[{"id":"a","image":"a.png","imageHash":"bb","imageAt":2,"text":"old","textAt":1}]"#;
        let merged: Vec<serde_json::Value> = serde_json::from_str(&merge_notes(local, remote)).unwrap();
        assert_eq!(merged[0]["imageHash"], "bb");
        assert_eq!(merged[0]["text"], "mine");
    }

    #[test]
    fn the_same_picture_seals_to_the_same_object() {
        let vault = [7u8; 32];
        let png = b"\x89PNG\r\n\x1a\nhello";
        let (hash, stored) = seal_blob(&vault, png).unwrap();
        let (again, stored_again) = seal_blob(&vault, png).unwrap();
        assert_eq!(hash, again);
        assert_eq!(stored, stored_again);
        assert_eq!(hash.len(), 64);
        assert_eq!(open_blob(&vault, &stored).unwrap(), png);
        assert!(open_blob(&[8u8; 32], &stored).is_err());
        assert_ne!(seal_blob(&vault, b"\x89PNG\r\n\x1a\nother").unwrap().0, hash);
    }

    #[test]
    fn newer_note_delete_is_not_put_back() {
        let local = r#"[{"id":"a","text":"mine","textAt":1}]"#;
        let remote = r#"[{"id":"a","text":"mine","textAt":1,"deletedAt":9}]"#;
        let merged: Vec<serde_json::Value> = serde_json::from_str(&merge_notes(local, remote)).unwrap();
        assert_eq!(merged[0]["deletedAt"], 9);
        assert_eq!(merged[0]["text"], "mine");
    }

    #[test]
    fn note_edit_after_a_delete_comes_back() {
        let local = r#"[{"id":"a","text":"again","textAt":10}]"#;
        let remote = r#"[{"id":"a","text":"old","textAt":1,"deletedAt":4}]"#;
        let merged: Vec<serde_json::Value> = serde_json::from_str(&merge_notes(local, remote)).unwrap();
        assert_eq!(merged[0].get("deletedAt").and_then(|value| value.as_u64()).unwrap_or(0), 0);
        assert_eq!(merged[0]["text"], "again");
    }

    #[test]
    fn newer_todo_wins_and_a_delete_stays_deleted() {
        let local = r#"{"items":[{"id":"a","title":"old","updatedAt":1},{"id":"b","title":"keep","updatedAt":3}],"projects":[{"name":"客户","color":"teal","updatedAt":2}],"prefs":{"pinned":false,"updatedAt":1}}"#;
        let remote = r#"{"items":[{"id":"a","title":"new","updatedAt":2},{"id":"b","title":"keep","deletedAt":4,"updatedAt":4}],"projects":[{"name":"客户","color":"coral","updatedAt":8}],"prefs":{"pinned":true,"updatedAt":6}}"#;
        let merged: serde_json::Value = serde_json::from_str(&merge_todos(local, remote)).unwrap();
        assert_eq!(merged["items"][0]["title"], "new");
        assert_eq!(merged["items"][1]["deletedAt"], 4);
        assert_eq!(merged["projects"][0]["color"], "coral");
        assert_eq!(merged["prefs"]["pinned"], true);
    }
}
