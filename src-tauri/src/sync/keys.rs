//! The device private keys, vault key, and recovery key stay in this file.
//! Windows seals it with DPAPI for the current user. The server never sees it.

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager, Runtime};
use zeroize::Zeroize;

use super::crypto::{self, DeviceKeys};

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Secrets {
    pub device_id: String,
    pub x25519: String,
    pub ed25519: String,
    #[serde(default)]
    pub vault: String,
    #[serde(default)]
    pub pending_vault: String,
    #[serde(default)]
    pub pending_generation: u32,
    #[serde(default)]
    pub recovery: String,
    #[serde(default)]
    pub generation: u32,
    #[serde(default)]
    pub key_exported: bool,
}

impl Drop for Secrets {
    fn drop(&mut self) {
        self.x25519.zeroize();
        self.ed25519.zeroize();
        self.vault.zeroize();
        self.pending_vault.zeroize();
        self.recovery.zeroize();
    }
}

impl Secrets {
    pub fn generate() -> Self {
        let keys = DeviceKeys::generate();
        Self {
            device_id: uuid_v4(),
            x25519: crypto::b64(&keys.x25519.to_bytes()),
            ed25519: crypto::b64(&keys.ed25519.to_bytes()),
            vault: String::new(),
            pending_vault: String::new(),
            pending_generation: 0,
            recovery: String::new(),
            generation: 0,
            key_exported: false,
        }
    }

    pub fn device_keys(&self) -> Result<DeviceKeys, String> {
        let x = fixed::<32>(&crypto::unb64(&self.x25519)?, "本机交换密钥")?;
        let e = fixed::<32>(&crypto::unb64(&self.ed25519)?, "本机签名密钥")?;
        Ok(DeviceKeys::from_bytes(&x, &e))
    }

    pub fn vault_key(&self) -> Result<[u8; 32], String> {
        if self.vault.is_empty() {
            return Err("这台电脑还没有保险库密钥".into());
        }
        fixed::<32>(&crypto::unb64(&self.vault)?, "保险库密钥")
    }

    pub fn recovery_key(&self) -> Result<[u8; 32], String> {
        if self.recovery.is_empty() {
            return Err("这台电脑还没有密钥文件".into());
        }
        fixed::<32>(&crypto::unb64(&self.recovery)?, "密钥文件")
    }
}

pub fn load<R: Runtime>(app: &AppHandle<R>) -> Result<Secrets, String> {
    let Some(path) = file(app) else {
        return Ok(Secrets::generate());
    };
    let bytes = match std::fs::read(&path) {
        Ok(bytes) if !bytes.is_empty() => bytes,
        _ => return Ok(Secrets::generate()),
    };
    let plain = unprotect(&bytes)?;
    serde_json::from_slice(&plain).map_err(|_| "本机密钥读不出来".to_string())
}

pub fn save<R: Runtime>(app: &AppHandle<R>, secrets: &Secrets) -> Result<(), String> {
    let Some(path) = file(app) else {
        return Err("找不到本机配置目录".into());
    };
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|err| format!("无法保存密钥：{err}"))?;
    }
    let plain = serde_json::to_vec(secrets).map_err(|_| "密钥无法保存".to_string())?;
    let sealed = protect(&plain)?;
    let tmp = path.with_extension("bin.tmp");
    std::fs::write(&tmp, sealed).map_err(|err| format!("无法保存密钥：{err}"))?;
    std::fs::rename(&tmp, path).map_err(|err| format!("无法保存密钥：{err}"))?;
    Ok(())
}

fn file<R: Runtime>(app: &AppHandle<R>) -> Option<std::path::PathBuf> {
    app.path().app_config_dir().ok().map(|dir| dir.join("sync-secret.bin"))
}

fn fixed<const N: usize>(raw: &[u8], label: &str) -> Result<[u8; N], String> {
    raw.try_into().map_err(|_| format!("{label}长度不对"))
}

fn uuid_v4() -> String {
    let mut bytes = crypto::random_bytes::<16>();
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    format!(
        "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7], bytes[8], bytes[9],
        bytes[10], bytes[11], bytes[12], bytes[13], bytes[14], bytes[15]
    )
}

#[cfg(windows)]
fn protect(plain: &[u8]) -> Result<Vec<u8>, String> {
    use windows_sys::Win32::Foundation::{LocalFree, HLOCAL};
    use windows_sys::Win32::Security::Cryptography::{CryptProtectData, CRYPT_INTEGER_BLOB};

    let mut input = CRYPT_INTEGER_BLOB {
        cbData: plain.len() as u32,
        pbData: plain.as_ptr() as *mut u8,
    };
    let mut output = CRYPT_INTEGER_BLOB { cbData: 0, pbData: std::ptr::null_mut() };
    let ok = unsafe {
        CryptProtectData(
            &mut input,
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null_mut(),
            std::ptr::null(),
            0x1,
            &mut output,
        )
    };
    if ok == 0 || output.pbData.is_null() {
        return Err("无法把密钥交给系统保护".into());
    }
    let sealed = unsafe { std::slice::from_raw_parts(output.pbData, output.cbData as usize) }.to_vec();
    unsafe {
        LocalFree(output.pbData as HLOCAL);
    }
    let mut out = Vec::with_capacity(sealed.len() + 1);
    out.push(1);
    out.extend_from_slice(&sealed);
    Ok(out)
}

#[cfg(windows)]
fn unprotect(stored: &[u8]) -> Result<Vec<u8>, String> {
    use windows_sys::Win32::Foundation::{LocalFree, HLOCAL};
    use windows_sys::Win32::Security::Cryptography::{CryptUnprotectData, CRYPT_INTEGER_BLOB};

    if stored.first() != Some(&1) || stored.len() < 2 {
        return Err("本机密钥格式不对".into());
    }
    let sealed = &stored[1..];
    let mut input = CRYPT_INTEGER_BLOB {
        cbData: sealed.len() as u32,
        pbData: sealed.as_ptr() as *mut u8,
    };
    let mut output = CRYPT_INTEGER_BLOB { cbData: 0, pbData: std::ptr::null_mut() };
    let ok = unsafe {
        CryptUnprotectData(
            &mut input,
            std::ptr::null_mut(),
            std::ptr::null(),
            std::ptr::null_mut(),
            std::ptr::null(),
            0x1,
            &mut output,
        )
    };
    if ok == 0 || output.pbData.is_null() {
        return Err("系统解不开本机密钥".into());
    }
    let plain = unsafe { std::slice::from_raw_parts(output.pbData, output.cbData as usize) }.to_vec();
    unsafe {
        LocalFree(output.pbData as HLOCAL);
    }
    Ok(plain)
}

#[cfg(not(windows))]
fn protect(plain: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(plain.len() + 1);
    out.push(0);
    out.extend_from_slice(plain);
    Ok(out)
}

#[cfg(not(windows))]
fn unprotect(stored: &[u8]) -> Result<Vec<u8>, String> {
    if stored.first() != Some(&0) {
        return Err("本机密钥格式不对".into());
    }
    Ok(stored[1..].to_vec())
}
