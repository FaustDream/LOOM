//! 凭据封装：仅保留 Windows DPAPI protect/unprotect，供媒体资料库数据源密钥使用。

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

/// 解密。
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
    use windows::Win32::Foundation::{HLOCAL, LocalFree};
    use windows::Win32::Security::Cryptography::{
        CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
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
                    let _ = LocalFree(Some(HLOCAL(self.0.pbData as *mut _)));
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
