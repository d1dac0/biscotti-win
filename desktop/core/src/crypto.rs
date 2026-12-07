//! At-rest protection for meeting text, equivalent to the .NET app's DPAPI use.
//!
//! Plaintext is encrypted with `CryptProtectData` scoped to the current Windows
//! user, then wrapped in a versioned ASCII envelope so the file is still
//! self-describing:
//!
//! ```text
//! v1:<base64 of the DPAPI blob>
//! ```
//!
//! Files written by the .NET app use a different container — the binary marker
//! `BISCOTTI-DPAPI:1\n` followed by the raw blob. [`unprotect`] reads both; new
//! writes always use `v1:`. See `desktop/docs/storage.md` for why.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine as _;
use zeroize::Zeroize;

use crate::{Error, Result};

/// Prefix of the envelope this crate writes.
pub const ENVELOPE_PREFIX: &str = "v1:";

/// Binary marker the .NET app writes; read-only for migration.
pub const LEGACY_PREFIX: &[u8] = b"BISCOTTI-DPAPI:1\n";

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Encrypts `plaintext` into a `v1:` envelope.
pub fn protect(plaintext: &[u8]) -> Result<Vec<u8>> {
    let blob = platform::protect(plaintext)?;
    let encoded = BASE64.encode(&blob);
    let mut envelope = Vec::with_capacity(ENVELOPE_PREFIX.len() + encoded.len());
    envelope.extend_from_slice(ENVELOPE_PREFIX.as_bytes());
    envelope.extend_from_slice(encoded.as_bytes());
    Ok(envelope)
}

/// Encrypts UTF-8 `text` into a `v1:` envelope.
pub fn protect_text(text: &str) -> Result<String> {
    let envelope = protect(text.as_bytes())?;
    // The envelope is ASCII by construction.
    String::from_utf8(envelope).map_err(|_| Error::BadEnvelope)
}

/// Decrypts a `v1:` envelope or a legacy `BISCOTTI-DPAPI:1` file.
pub fn unprotect(envelope: &[u8]) -> Result<Vec<u8>> {
    if let Some(blob) = envelope.strip_prefix(LEGACY_PREFIX) {
        return platform::unprotect(blob);
    }
    if let Some(rest) = envelope.strip_prefix(b"BISCOTTI-DPAPI:") {
        let version = rest.split(|byte| *byte == b'\n').next().unwrap_or_default();
        return Err(Error::UnsupportedEnvelope(format!(
            "BISCOTTI-DPAPI:{}",
            String::from_utf8_lossy(version)
        )));
    }
    if let Some(encoded) = envelope.strip_prefix(ENVELOPE_PREFIX.as_bytes()) {
        let encoded = std::str::from_utf8(encoded).map_err(|_| Error::BadEnvelope)?;
        let blob = BASE64
            .decode(encoded.trim())
            .map_err(|_| Error::BadEnvelope)?;
        return platform::unprotect(&blob);
    }
    if let Some(version) = unsupported_version(envelope) {
        return Err(Error::UnsupportedEnvelope(version));
    }
    Err(Error::BadEnvelope)
}

/// Decrypts an envelope into UTF-8 text.
pub fn unprotect_text(envelope: &[u8]) -> Result<String> {
    let mut plaintext = unprotect(envelope)?;
    let decoded = String::from_utf8(plaintext.clone());
    plaintext.zeroize();
    decoded.map_err(|_| Error::NotText)
}

/// Writes `plaintext` to `path` as a protected envelope, atomically.
///
/// The sequence is: encrypt, write a uniquely named temp file beside the
/// target, flush it to disk, read it back and decrypt it to prove the copy is
/// good, then rename it over `path`. A crash or failure at any point leaves
/// the previous file untouched and removes the temp file.
pub fn write_protected_atomic(path: &Path, plaintext: &[u8]) -> Result<()> {
    let mut envelope = protect(plaintext)?;
    let temp = temp_path(path);
    let outcome = write_and_replace(&temp, path, &envelope, plaintext);
    envelope.zeroize();
    let _ = fs::remove_file(&temp);
    outcome
}

fn write_and_replace(temp: &Path, path: &Path, envelope: &[u8], plaintext: &[u8]) -> Result<()> {
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(temp)
        .map_err(|source| crate::io_error("create", temp, source))?;
    file.write_all(envelope)
        .map_err(|source| crate::io_error("write", temp, source))?;
    file.sync_all()
        .map_err(|source| crate::io_error("flush", temp, source))?;
    drop(file);

    let written = fs::read(temp).map_err(|source| crate::io_error("read back", temp, source))?;
    let mut verified = unprotect(&written)?;
    let matches = verified == plaintext;
    verified.zeroize();
    if !matches {
        return Err(Error::InvalidInput(format!(
            "the protected copy at {} did not round-trip; the existing file was left untouched",
            path.display()
        )));
    }

    fs::rename(temp, path).map_err(|source| crate::io_error("replace", path, source))
}

/// Writes `bytes` to `path` atomically, without protection.
///
/// Only for files that were already plaintext (preferences). Meeting text must
/// go through [`write_protected_atomic`].
pub(crate) fn write_plain_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let temp = temp_path(path);
    let outcome = write_plain(&temp, path, bytes);
    let _ = fs::remove_file(&temp);
    outcome
}

fn write_plain(temp: &Path, path: &Path, bytes: &[u8]) -> Result<()> {
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(temp)
        .map_err(|source| crate::io_error("create", temp, source))?;
    file.write_all(bytes)
        .map_err(|source| crate::io_error("write", temp, source))?;
    file.sync_all()
        .map_err(|source| crate::io_error("flush", temp, source))?;
    drop(file);
    fs::rename(temp, path).map_err(|source| crate::io_error("replace", path, source))
}

/// A sibling temp path that no other save in this process will reuse.
fn temp_path(path: &Path) -> PathBuf {
    let suffix = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".tmp-{}-{suffix}", std::process::id()));
    path.with_file_name(name)
}

/// Extracts the version from an envelope that is recognisably ours but not v1.
fn unsupported_version(envelope: &[u8]) -> Option<String> {
    let head = &envelope[..envelope.len().min(16)];
    let text = std::str::from_utf8(head).ok()?;
    let (version, _) = text.split_once(':')?;
    let mut chars = version.chars();
    let looks_like_version = chars.next() == Some('v') && chars.all(|c| c.is_ascii_digit());
    looks_like_version.then(|| version.to_owned())
}

#[cfg(windows)]
mod platform {
    use super::{Error, Result};
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{LocalFree, HLOCAL};
    use windows::Win32::Security::Cryptography::{
        CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
    };

    pub(super) fn protect(plaintext: &[u8]) -> Result<Vec<u8>> {
        let input = blob(plaintext)?;
        let mut output = CRYPT_INTEGER_BLOB::default();
        // SAFETY: `input` points at `plaintext` for the duration of the call and
        // `output` is a writable blob DPAPI fills with a LocalAlloc'd buffer.
        unsafe {
            CryptProtectData(
                &input,
                PCWSTR::null(),
                None,
                None,
                None,
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
            .map_err(|_| Error::Protect)?;
            Ok(take(output))
        }
    }

    pub(super) fn unprotect(ciphertext: &[u8]) -> Result<Vec<u8>> {
        if ciphertext.is_empty() {
            return Err(Error::BadEnvelope);
        }
        let input = blob(ciphertext)?;
        let mut output = CRYPT_INTEGER_BLOB::default();
        // SAFETY: `input` points at `ciphertext` for the duration of the call and
        // `output` is a writable blob DPAPI fills with a LocalAlloc'd buffer.
        unsafe {
            CryptUnprotectData(
                &input,
                None,
                None,
                None,
                None,
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
            .map_err(|_| Error::Decrypt)?;
            Ok(take(output))
        }
    }

    fn blob(bytes: &[u8]) -> Result<CRYPT_INTEGER_BLOB> {
        let length = u32::try_from(bytes.len()).map_err(|_| {
            Error::InvalidInput("the value is too large for Windows data protection".to_owned())
        })?;
        Ok(CRYPT_INTEGER_BLOB {
            cbData: length,
            pbData: bytes.as_ptr().cast_mut(),
        })
    }

    /// Copies a DPAPI output blob into a `Vec` and frees it with `LocalFree`.
    ///
    /// # Safety
    ///
    /// `blob` must be a blob returned by DPAPI that has not been freed yet.
    unsafe fn take(blob: CRYPT_INTEGER_BLOB) -> Vec<u8> {
        if blob.pbData.is_null() || blob.cbData == 0 {
            return Vec::new();
        }
        // SAFETY: DPAPI guarantees `pbData` points at `cbData` readable bytes.
        let bytes =
            unsafe { std::slice::from_raw_parts(blob.pbData, blob.cbData as usize) }.to_vec();
        // SAFETY: the buffer came from LocalAlloc inside DPAPI and is freed once.
        unsafe {
            let _ = LocalFree(Some(HLOCAL(blob.pbData.cast())));
        }
        bytes
    }
}

#[cfg(not(windows))]
mod platform {
    use super::{Error, Result};

    pub(super) fn protect(_plaintext: &[u8]) -> Result<Vec<u8>> {
        Err(Error::UnsupportedPlatform)
    }

    pub(super) fn unprotect(_ciphertext: &[u8]) -> Result<Vec<u8>> {
        Err(Error::UnsupportedPlatform)
    }
}
