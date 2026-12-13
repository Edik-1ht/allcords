//! Update signatures with Windows' own cryptography (CNG): SHA-256 and ECDSA P-256.
//! The app only verifies; the publish tool (src/bin/allcords-publish.rs) also signs.
#![allow(dead_code)]

use anyhow::{Result, bail, ensure};
use windows::{
    Win32::Security::Cryptography::{
        BCRYPT_ECCPRIVATE_BLOB, BCRYPT_ECCPUBLIC_BLOB, BCRYPT_ECDSA_P256_ALG_HANDLE,
        BCRYPT_FLAGS, BCRYPT_KEY_HANDLE, BCRYPT_SHA256_ALG_HANDLE, BCryptDestroyKey,
        BCryptExportKey, BCryptFinalizeKeyPair, BCryptGenerateKeyPair, BCryptHash,
        BCryptImportKeyPair, BCryptSignHash, BCryptVerifySignature,
    },
    core::PCWSTR,
};

/// What a release signature covers: the version and the exact bytes of the exe.
pub fn release_message(version: &str, sha256_hex: &str) -> Vec<u8> {
    format!("allcords-update\n{version}\n{sha256_hex}\n").into_bytes()
}

pub fn sha256(data: &[u8]) -> Result<[u8; 32]> {
    let mut out = [0u8; 32];
    let status = unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, data, &mut out) };
    ensure!(status.is_ok(), "SHA-256 indisponible ({:#x}).", status.0);
    Ok(out)
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn unhex(text: &str) -> Result<Vec<u8>> {
    let text = text.trim();
    ensure!(text.len() % 2 == 0, "Hexadécimal invalide.");
    (0..text.len())
        .step_by(2)
        .map(|i| Ok(u8::from_str_radix(&text[i..i + 2], 16)?))
        .collect()
}

struct Key(BCRYPT_KEY_HANDLE);

impl Drop for Key {
    fn drop(&mut self) {
        unsafe {
            let _ = BCryptDestroyKey(self.0);
        }
    }
}

fn import(blob: &[u8], kind: PCWSTR) -> Result<Key> {
    let mut key = BCRYPT_KEY_HANDLE::default();
    let status =
        unsafe { BCryptImportKeyPair(BCRYPT_ECDSA_P256_ALG_HANDLE, None, kind, &mut key, blob, 0) };
    ensure!(status.is_ok(), "Clé de signature invalide ({:#x}).", status.0);
    Ok(Key(key))
}

fn export(key: &Key, kind: PCWSTR) -> Result<Vec<u8>> {
    let mut size = 0u32;
    let status = unsafe { BCryptExportKey(key.0, None, kind, None, &mut size, 0) };
    ensure!(status.is_ok(), "Export de clé impossible ({:#x}).", status.0);
    let mut blob = vec![0u8; size as usize];
    let status = unsafe { BCryptExportKey(key.0, None, kind, Some(&mut blob), &mut size, 0) };
    ensure!(status.is_ok(), "Export de clé impossible ({:#x}).", status.0);
    blob.truncate(size as usize);
    Ok(blob)
}

/// A new key pair: (private blob, public blob).
pub fn generate() -> Result<(Vec<u8>, Vec<u8>)> {
    let mut handle = BCRYPT_KEY_HANDLE::default();
    let status = unsafe { BCryptGenerateKeyPair(BCRYPT_ECDSA_P256_ALG_HANDLE, &mut handle, 256, 0) };
    ensure!(status.is_ok(), "Création de clé impossible ({:#x}).", status.0);
    let key = Key(handle);
    let status = unsafe { BCryptFinalizeKeyPair(key.0, 0) };
    ensure!(status.is_ok(), "Création de clé impossible ({:#x}).", status.0);
    Ok((export(&key, BCRYPT_ECCPRIVATE_BLOB)?, export(&key, BCRYPT_ECCPUBLIC_BLOB)?))
}

pub fn public_from_private(private: &[u8]) -> Result<Vec<u8>> {
    export(&import(private, BCRYPT_ECCPRIVATE_BLOB)?, BCRYPT_ECCPUBLIC_BLOB)
}

pub fn sign(private: &[u8], message: &[u8]) -> Result<Vec<u8>> {
    let key = import(private, BCRYPT_ECCPRIVATE_BLOB)?;
    let digest = sha256(message)?;
    let mut size = 0u32;
    let status = unsafe { BCryptSignHash(key.0, None, &digest, None, &mut size, BCRYPT_FLAGS(0)) };
    ensure!(status.is_ok(), "Signature impossible ({:#x}).", status.0);
    let mut signature = vec![0u8; size as usize];
    let status = unsafe {
        BCryptSignHash(key.0, None, &digest, Some(&mut signature), &mut size, BCRYPT_FLAGS(0))
    };
    ensure!(status.is_ok(), "Signature impossible ({:#x}).", status.0);
    signature.truncate(size as usize);
    Ok(signature)
}

pub fn verify(public: &[u8], message: &[u8], signature: &[u8]) -> Result<()> {
    let key = import(public, BCRYPT_ECCPUBLIC_BLOB)?;
    let digest = sha256(message)?;
    let status =
        unsafe { BCryptVerifySignature(key.0, None, &digest, signature, BCRYPT_FLAGS(0)) };
    if status.is_err() {
        bail!("La signature de la mise à jour est invalide.");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_known_value() {
        assert_eq!(
            hex(&sha256(b"abc").unwrap()),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn sign_then_verify_and_reject_tampering() {
        let (private, public) = generate().unwrap();
        assert_eq!(public_from_private(&private).unwrap(), public);
        let message = release_message("9.9.9", &hex(&sha256(b"exe").unwrap()));
        let signature = sign(&private, &message).unwrap();
        verify(&public, &message, &signature).unwrap();
        let other = release_message("9.9.8", &hex(&sha256(b"exe").unwrap()));
        assert!(verify(&public, &other, &signature).is_err());
        let (_, stranger) = generate().unwrap();
        assert!(verify(&stranger, &message, &signature).is_err());
        assert_eq!(unhex(&hex(&signature)).unwrap(), signature);
    }
}
