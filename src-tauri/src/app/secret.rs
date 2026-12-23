//! 凭据封装：账号凭据按账号单独加密。
//!
//! 桌面端（Windows）用 DPAPI，与当前 Windows 用户绑定。
//! 服务器版签到服务不读本模块——它直接读导出的明文 JSON，不做任何加解密。

use crate::app::error::{AppError, ErrorKind, Result};

/// 加密。返回可直接存进 BLOB 列的字节。
pub fn protect(plain: &[u8]) -> Result<Vec<u8>> {
    if plain.is_empty() {
        return Err(AppError::new(ErrorKind::Crypto, "待加密内容为空"));
    }
    #[cfg(windows)]
    {
        dpapi(plain, true)
    }
    #[cfg(not(windows))]
    {
        Ok(plain.to_vec())
    }
}

/// 解密。服务器版不使用；桌面端解 DPAPI 密文。
pub fn unprotect(blob: &[u8]) -> Result<Vec<u8>> {
    if blob.is_empty() {
        return Err(AppError::new(ErrorKind::Crypto, "待解密内容为空"));
    }
    #[cfg(windows)]
    {
        dpapi(blob, false)
    }
    #[cfg(not(windows))]
    {
        Ok(blob.to_vec())
    }
}

// ---------------------------------------------------------------- Windows DPAPI

#[cfg(windows)]
fn dpapi(input: &[u8], encrypt: bool) -> Result<Vec<u8>> {
    use windows::Win32::Foundation::{LocalFree, HLOCAL};
    use windows::Win32::Security::Cryptography::{
        CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
    };

    let in_blob = CRYPT_INTEGER_BLOB {
        cbData: input.len() as u32,
        pbData: input.as_ptr() as *mut u8,
    };
    let mut out_blob = CRYPT_INTEGER_BLOB::default();

    let ok = unsafe {
        if encrypt {
            CryptProtectData(
                &in_blob,
                windows::core::PCWSTR::null(),
                None,
                None,
                None,
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out_blob,
            )
        } else {
            CryptUnprotectData(
                &in_blob,
                None,
                None,
                None,
                None,
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out_blob,
            )
        }
    };

    struct BlobGuard(CRYPT_INTEGER_BLOB);
    impl Drop for BlobGuard {
        fn drop(&mut self) {
            if !self.0.pbData.is_null() {
                unsafe {
                    let _ = LocalFree(HLOCAL(self.0.pbData as *mut _));
                }
            }
        }
    }
    let _guard = BlobGuard(out_blob);
    ok.map_err(|e| {
        AppError::new(
            ErrorKind::Crypto,
            if encrypt {
                "加密失败"
            } else {
                "解密失败（可能不是本机/本用户加密的数据）"
            },
        )
        .with_detail(e.to_string())
    })?;

    if out_blob.pbData.is_null() || out_blob.cbData == 0 {
        return Ok(Vec::new());
    }
    Ok(unsafe { std::slice::from_raw_parts(out_blob.pbData, out_blob.cbData as usize) }.to_vec())
}

// ---------------------------------------------------------------- Chromium 信封

/// 从客户端的 Local State 取出 Chromium 主密钥。
pub fn chromium_key(local_state: &std::path::Path) -> Result<aes_gcm::Key<aes_gcm::Aes256Gcm>> {
    let raw = std::fs::read(local_state)
        .map_err(|e| AppError::new(ErrorKind::Io, format!("读取 Local State 失败：{e}")))?;
    let json: serde_json::Value = serde_json::from_slice(&raw)
        .map_err(|e| AppError::new(ErrorKind::Invalid, format!("Local State 不是 JSON：{e}")))?;
    let encoded = json
        .pointer("/os_crypt/encrypted_key")
        .and_then(|v| v.as_str())
        .ok_or_else(|| AppError::new(ErrorKind::Invalid, "Local State 里没有 os_crypt.encrypted_key"))?;
    use base64::Engine;
    let blob = base64::engine::general_purpose::STANDARD
        .decode(encoded.trim().as_bytes())
        .map_err(|e| AppError::new(ErrorKind::Invalid, format!("encrypted_key 不是合法 base64：{e}")))?;
    if blob.len() < 5 || &blob[..5] != b"DPAPI" {
        return Err(AppError::new(ErrorKind::Crypto, "encrypted_key 前缀不是 DPAPI"));
    }
    let key = unprotect(&blob[5..])?;
    if key.len() != 32 {
        return Err(AppError::new(
            ErrorKind::Crypto,
            format!("Chromium 主密钥长度异常：{} 字节", key.len()),
        ));
    }
    Ok(*aes_gcm::Key::<aes_gcm::Aes256Gcm>::from_slice(&key))
}

/// 解开 Chromium 的 v10 / v11 信封：3 字节前缀 + 12 字节 nonce + 密文。
pub fn chromium_open(key: &aes_gcm::Key<aes_gcm::Aes256Gcm>, blob: &[u8]) -> Result<Vec<u8>> {
    use aes_gcm::aead::{Aead, KeyInit};
    if blob.len() < 15 || !matches!(&blob[..3], b"v10" | b"v11") {
        return Err(AppError::new(ErrorKind::Crypto, "不是 v10/v11 信封"));
    }
    let cipher = aes_gcm::Aes256Gcm::new(key);
    let nonce = aes_gcm::Nonce::from_slice(&blob[3..15]);
    cipher.decrypt(nonce, &blob[15..]).map_err(|_| {
        AppError::new(ErrorKind::Crypto, "AES-GCM 解密失败（密钥不匹配或密文被改）")
    })
}

/// 把明文重新封成 v10 信封（与 chromium_open 对称）。
pub fn chromium_seal(key: &aes_gcm::Key<aes_gcm::Aes256Gcm>, plain: &[u8]) -> Result<Vec<u8>> {
    use aes_gcm::aead::{Aead, KeyInit};
    let mut nonce = [0u8; 12];
    getrandom::getrandom(&mut nonce)
        .map_err(|e| AppError::new(ErrorKind::Crypto, format!("取随机数失败：{e}")))?;
    let ciphertext = aes_gcm::Aes256Gcm::new(key)
        .encrypt(aes_gcm::Nonce::from_slice(&nonce), plain)
        .map_err(|_| AppError::new(ErrorKind::Crypto, "AES-GCM 加密失败"))?;
    let mut blob = b"v10".to_vec();
    blob.extend_from_slice(&nonce);
    blob.extend_from_slice(&ciphertext);
    Ok(blob)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chromium_envelope_roundtrip() {
        use aes_gcm::aead::{Aead, KeyInit};
        let key = aes_gcm::Key::<aes_gcm::Aes256Gcm>::from_slice(&[7u8; 32]).to_owned();
        let cipher = aes_gcm::Aes256Gcm::new(&key);
        let nonce_bytes = [3u8; 12];
        let ciphertext = cipher
            .encrypt(aes_gcm::Nonce::from_slice(&nonce_bytes), br#"{"token":"tk"}"#.as_ref())
            .unwrap();
        let mut blob = b"v10".to_vec();
        blob.extend_from_slice(&nonce_bytes);
        blob.extend_from_slice(&ciphertext);
        assert_eq!(chromium_open(&key, &blob).unwrap(), br#"{"token":"tk"}"#);
    }

    #[test]
    fn chromium_accepts_v11_envelope() {
        let key = aes_gcm::Key::<aes_gcm::Aes256Gcm>::from_slice(&[9u8; 32]).to_owned();
        let mut blob = chromium_seal(&key, b"cookie-value").unwrap();
        blob[..3].copy_from_slice(b"v11");
        assert_eq!(chromium_open(&key, &blob).unwrap(), b"cookie-value");
    }

    #[test]
    fn chromium_wrong_envelope_prefix_is_rejected() {
        let key = aes_gcm::Key::<aes_gcm::Aes256Gcm>::from_slice(&[0u8; 32]).to_owned();
        assert!(chromium_open(&key, b"v11-whatever").is_err());
        assert!(chromium_open(&key, b"v10short").is_err());
        assert!(chromium_open(&key, b"v20-whatever").is_err());
    }
}
