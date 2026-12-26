//! Portable encrypted text snapshot v1. The original desktop header is also the AAD.
use argon2::{Algorithm, Argon2, Params, Version};
use chacha20poly1305::{
    aead::{Aead, KeyInit, Payload},
    XChaCha20Poly1305, XNonce,
};
use rand::{rngs::OsRng, RngCore};
use serde::{Deserialize, Serialize};
use zeroize::{Zeroize, Zeroizing};

use crate::sync_cipher::Invalid;
type Result<T> = std::result::Result<T, Invalid>;
pub const MAX_ENVELOPE_BYTES: usize = 64 * 1024;
pub use crate::sync_journal::MAX_ITEMS;
use crate::sync_journal::MAX_ITEM_BYTES as MAX_TEXT_BYTES;
const MAGIC: &[u8] = b"PASTE3000SYNC1";
const SALT_LEN: usize = 16;
const NONCE_LEN: usize = 24;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Snapshot {
    items: Vec<String>,
}

fn invalid() -> Invalid {
    Invalid
}

pub fn validate_items(items: &[String]) -> Result<()> {
    if items.is_empty()
        || items.len() > MAX_ITEMS
        || items.iter().any(|text| {
            text.is_empty()
                || text.len() > MAX_TEXT_BYTES
                || !crate::sync_cipher::safe_text(text)
                || crate::detect::detect_text_sub_kind(text).is_some()
        })
    {
        return Err(invalid());
    }
    Ok(())
}

fn key(passphrase: &str, salt: &[u8]) -> Result<Zeroizing<[u8; 32]>> {
    if !(12..=128).contains(&passphrase.len()) || passphrase.chars().any(char::is_control) {
        return Err(Invalid);
    }
    let parameters = Params::new(64 * 1024, 3, 1, Some(32)).map_err(|_| invalid())?;
    let kdf = Argon2::new(Algorithm::Argon2id, Version::V0x13, parameters);
    let mut key = Zeroizing::new([0; 32]);
    kdf.hash_password_into(passphrase.as_bytes(), salt, &mut *key)
        .map_err(|_| invalid())?;
    Ok(key)
}

pub fn seal(items: Vec<String>, passphrase: &str) -> Result<Vec<u8>> {
    let mut snapshot = Snapshot { items };
    let encoded = validate_items(&snapshot.items)
        .and_then(|_| serde_json::to_vec(&snapshot).map_err(|_| Invalid));
    snapshot.items.zeroize();
    let serialized = encoded?;
    let plaintext = Zeroizing::new(serialized);
    let mut salt = [0; SALT_LEN];
    let mut nonce = [0; NONCE_LEN];
    OsRng.try_fill_bytes(&mut salt).map_err(|_| invalid())?;
    OsRng.try_fill_bytes(&mut nonce).map_err(|_| invalid())?;
    let key = key(passphrase, &salt)?;
    let cipher = XChaCha20Poly1305::new_from_slice(&*key).map_err(|_| invalid())?;
    let mut header = Vec::with_capacity(MAGIC.len() + SALT_LEN + NONCE_LEN);
    header.extend_from_slice(MAGIC);
    header.extend_from_slice(&salt);
    header.extend_from_slice(&nonce);
    let encrypted = cipher
        .encrypt(
            XNonce::from_slice(&nonce),
            Payload {
                msg: &plaintext,
                aad: &header,
            },
        )
        .map_err(|_| invalid())?;
    header.extend_from_slice(&encrypted);
    if header.len() > MAX_ENVELOPE_BYTES {
        return Err(invalid());
    }
    Ok(header)
}

pub fn envelope_valid(bytes: &[u8]) -> bool {
    bytes.starts_with(MAGIC)
        && bytes.len() >= MAGIC.len() + SALT_LEN + NONCE_LEN + 16
        && bytes.len() <= MAX_ENVELOPE_BYTES
}

pub fn open(bytes: &[u8], passphrase: &str) -> Result<Vec<String>> {
    if !envelope_valid(bytes) {
        return Err(invalid());
    }
    let nonce_start = MAGIC.len() + SALT_LEN;
    let header_end = nonce_start + NONCE_LEN;
    let key = key(passphrase, &bytes[MAGIC.len()..nonce_start])?;
    let cipher = XChaCha20Poly1305::new_from_slice(&*key).map_err(|_| invalid())?;
    let plaintext = Zeroizing::new(
        cipher
            .decrypt(
                XNonce::from_slice(&bytes[nonce_start..header_end]),
                Payload {
                    msg: &bytes[header_end..],
                    aad: &bytes[..header_end],
                },
            )
            .map_err(|_| invalid())?,
    );
    let snapshot: Snapshot = serde_json::from_slice(&plaintext).map_err(|_| invalid())?;
    validate_items(&snapshot.items)?;
    Ok(snapshot.items)
}
