//! Envelope encryption for memory content.
//!
//! Format: `v1.<keyId>.<purpose>.<iv>.<tag>.<ciphertext>` with base64url
//! (unpadded) parts. A master key is derived per purpose with HKDF-SHA256 so
//! keys for different uses never overlap. Key rotation keeps old keys in the
//! keyring: new ciphertexts use the active key, while existing rows stay
//! readable by key id.
//!
//! AAD binds a ciphertext to its row (`remembera:v1:memory:<id>:content`), so
//! copying a ciphertext from one row to another fails authentication.

use std::collections::HashMap;

use aes_gcm::aead::consts::U12;
use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Nonce};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use hkdf::Hkdf;
use sha2::Sha256;
use zeroize::Zeroize;

use crate::error::{RememberaError, Result};

const VERSION: &str = "v1";
const IV_BYTES: usize = 12;
const TAG_BYTES: usize = 16;

/// Master key length in bytes.
pub const MASTER_KEY_BYTES: usize = 32;

type AesNonce = Nonce<U12>;

/// Domain separation for derived keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Purpose {
    /// Memory content at rest.
    Fields,
    /// Deterministic lookup indexes (blind index).
    BlindIndex,
    /// Session tokens or other bearer secrets.
    Tokens,
}

impl Purpose {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Fields => "fields",
            Self::BlindIndex => "blindindex",
            Self::Tokens => "tokens",
        }
    }

    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "fields" => Self::Fields,
            "blindindex" => Self::BlindIndex,
            "tokens" => Self::Tokens,
            _ => return None,
        })
    }
}

/// Derive a purpose-specific 32-byte key from a master key.
#[must_use]
pub fn derive_key(master: &[u8], purpose: Purpose) -> [u8; MASTER_KEY_BYTES] {
    let hkdf = Hkdf::<Sha256>::new(Some(b"remembera.v1"), master);
    let info = format!("remembera:{}:v1", purpose.as_str());
    let mut out = [0u8; MASTER_KEY_BYTES];
    hkdf.expand(info.as_bytes(), &mut out)
        .expect("32 bytes is a valid HKDF-SHA256 output length");
    out
}

/// A set of master keys plus the active key id.
pub struct Keyring {
    active_key_id: String,
    keys: HashMap<String, [u8; MASTER_KEY_BYTES]>,
}

impl Drop for Keyring {
    fn drop(&mut self) {
        for key in self.keys.values_mut() {
            key.zeroize();
        }
    }
}

impl Keyring {
    /// Build from validated keys.
    pub fn new(
        keys: HashMap<String, [u8; MASTER_KEY_BYTES]>,
        active_key_id: impl Into<String>,
    ) -> Result<Self> {
        let active_key_id = active_key_id.into();
        if !valid_key_id(&active_key_id) {
            return Err(RememberaError::Crypto(
                "active key id must match [A-Za-z0-9_-]{1,32}".to_string(),
            ));
        }
        if keys.is_empty() {
            return Err(RememberaError::Crypto(
                "keyring must contain at least one key".to_string(),
            ));
        }
        for id in keys.keys() {
            if !valid_key_id(id) {
                return Err(RememberaError::Crypto(format!(
                    "key id \"{id}\" must match [A-Za-z0-9_-]{{1,32}}"
                )));
            }
        }
        if !keys.contains_key(&active_key_id) {
            return Err(RememberaError::Crypto(format!(
                "active key \"{active_key_id}\" is not in the keyring"
            )));
        }
        Ok(Self {
            active_key_id,
            keys,
        })
    }

    /// Parse `REMEMBRA_MASTER_KEYS`: a JSON object of keyId -> base64 32-byte key.
    pub fn parse(json: &str, active_key_id: &str) -> Result<Self> {
        let parsed: serde_json::Value = serde_json::from_str(json)
            .map_err(|_| RememberaError::Crypto("master keys are not valid JSON".to_string()))?;
        let object = parsed.as_object().ok_or_else(|| {
            RememberaError::Crypto(
                "master keys must be a JSON object of keyId -> base64 key".to_string(),
            )
        })?;
        let mut keys = HashMap::with_capacity(object.len());
        for (id, value) in object {
            let encoded = value.as_str().ok_or_else(|| {
                RememberaError::Crypto(format!("key \"{id}\" must be a base64 string"))
            })?;
            let bytes = decode_base64(encoded).map_err(|()| {
                RememberaError::Crypto(format!("key \"{id}\" is not valid base64"))
            })?;
            if bytes.len() != MASTER_KEY_BYTES {
                return Err(RememberaError::Crypto(format!(
                    "key \"{id}\" must be {MASTER_KEY_BYTES} bytes, got {}",
                    bytes.len()
                )));
            }
            let mut key = [0u8; MASTER_KEY_BYTES];
            key.copy_from_slice(&bytes);
            keys.insert(id.clone(), key);
        }
        Self::new(keys, active_key_id)
    }

    #[must_use]
    pub fn active_key_id(&self) -> &str {
        &self.active_key_id
    }

    #[must_use]
    pub fn has_key(&self, key_id: &str) -> bool {
        self.keys.contains_key(key_id)
    }

    fn derive(&self, key_id: &str, purpose: Purpose) -> Result<[u8; MASTER_KEY_BYTES]> {
        let master = self.keys.get(key_id).ok_or_else(|| {
            RememberaError::Crypto(format!("unknown encryption key \"{key_id}\""))
        })?;
        Ok(derive_key(master, purpose))
    }
}

/// Generate a fresh base64 master key for `REMEMBRA_MASTER_KEYS`.
#[must_use]
pub fn generate_master_key() -> String {
    use rand::Rng;
    let mut key = [0u8; MASTER_KEY_BYTES];
    rand::rng().fill_bytes(&mut key);
    base64::engine::general_purpose::STANDARD.encode(key)
}

/// Build the row-bound AAD for a memory's content column.
#[must_use]
pub fn memory_aad(memory_id: &str) -> String {
    format!("remembera:{VERSION}:memory:{memory_id}:content")
}

/// Encrypt a UTF-8 string.
pub fn seal(plaintext: &str, keyring: &Keyring, purpose: Purpose, aad: &str) -> Result<String> {
    if aad.is_empty() {
        return Err(RememberaError::Crypto("AAD must not be empty".to_string()));
    }
    let key_id = keyring.active_key_id();
    let key = keyring.derive(key_id, purpose)?;
    let mut iv = [0u8; IV_BYTES];
    {
        use rand::Rng;
        rand::rng().fill_bytes(&mut iv);
    }
    seal_with_iv(plaintext, &key, key_id, purpose, aad, &iv)
}

/// Decrypt a value produced by [`seal`].
pub fn open(sealed: &str, keyring: &Keyring, purpose: Purpose, aad: &str) -> Result<String> {
    let parts: Vec<&str> = sealed.split('.').collect();
    if parts.len() != 6 {
        return Err(RememberaError::Crypto(
            "sealed value is malformed".to_string(),
        ));
    }
    let (version, key_id, purpose_str, iv_part, tag_part, ct_part) =
        (parts[0], parts[1], parts[2], parts[3], parts[4], parts[5]);
    if version != VERSION || key_id.is_empty() || purpose_str.is_empty() {
        return Err(RememberaError::Crypto(
            "sealed value is malformed".to_string(),
        ));
    }
    let parsed_purpose = Purpose::parse(purpose_str)
        .ok_or_else(|| RememberaError::Crypto("sealed value has unknown purpose".to_string()))?;
    if parsed_purpose != purpose {
        return Err(RememberaError::Crypto(
            "sealed value has wrong purpose".to_string(),
        ));
    }
    let key = keyring.derive(key_id, purpose)?;
    let iv = URL_SAFE_NO_PAD
        .decode(iv_part)
        .map_err(|_| RememberaError::Crypto("sealed value has invalid IV".to_string()))?;
    let tag = URL_SAFE_NO_PAD
        .decode(tag_part)
        .map_err(|_| RememberaError::Crypto("sealed value has invalid tag".to_string()))?;
    let ciphertext = URL_SAFE_NO_PAD
        .decode(ct_part)
        .map_err(|_| RememberaError::Crypto("sealed value has invalid ciphertext".to_string()))?;
    if iv.len() != IV_BYTES || tag.len() != TAG_BYTES {
        return Err(RememberaError::Crypto(
            "sealed value has invalid length".to_string(),
        ));
    }
    let cipher = Aes256Gcm::new_from_slice(&key)
        .map_err(|_| RememberaError::Crypto("invalid key length".to_string()))?;
    let mut nonce_bytes = [0u8; IV_BYTES];
    nonce_bytes.copy_from_slice(&iv);
    let nonce: AesNonce = nonce_bytes.into();
    let mut payload = Vec::with_capacity(ciphertext.len() + TAG_BYTES);
    payload.extend_from_slice(&ciphertext);
    payload.extend_from_slice(&tag);
    let plaintext = cipher
        .decrypt(
            &nonce,
            Payload {
                msg: &payload,
                aad: aad.as_bytes(),
            },
        )
        .map_err(|_| {
            RememberaError::Crypto("sealed value is invalid or was tampered with".to_string())
        })?;
    String::from_utf8(plaintext)
        .map_err(|_| RememberaError::Crypto("sealed value is not UTF-8".to_string()))
}

fn seal_with_iv(
    plaintext: &str,
    key: &[u8; MASTER_KEY_BYTES],
    key_id: &str,
    purpose: Purpose,
    aad: &str,
    iv: &[u8; IV_BYTES],
) -> Result<String> {
    if aad.is_empty() {
        return Err(RememberaError::Crypto("AAD must not be empty".to_string()));
    }
    let cipher = Aes256Gcm::new_from_slice(key)
        .map_err(|_| RememberaError::Crypto("invalid key length".to_string()))?;
    let nonce: AesNonce = (*iv).into();
    let mut out = cipher
        .encrypt(
            &nonce,
            Payload {
                msg: plaintext.as_bytes(),
                aad: aad.as_bytes(),
            },
        )
        .map_err(|_| RememberaError::Crypto("encryption failed".to_string()))?;
    if out.len() < TAG_BYTES {
        return Err(RememberaError::Crypto(
            "encryption produced no tag".to_string(),
        ));
    }
    let tag_start = out.len() - TAG_BYTES;
    let tag: Vec<u8> = out.drain(tag_start..).collect();
    let ciphertext = out;
    Ok([
        VERSION.to_string(),
        key_id.to_string(),
        purpose.as_str().to_string(),
        URL_SAFE_NO_PAD.encode(iv),
        URL_SAFE_NO_PAD.encode(&tag),
        URL_SAFE_NO_PAD.encode(&ciphertext),
    ]
    .join("."))
}

/// Deterministic keyed index over sensitive values (equality lookup).
#[must_use]
pub fn blind_index(value: &str, keyring: &Keyring) -> Option<String> {
    use hmac::{Hmac, Mac};
    let key = keyring
        .derive(keyring.active_key_id(), Purpose::BlindIndex)
        .ok()?;
    let mut mac = Hmac::<Sha256>::new_from_slice(&key).ok()?;
    mac.update(value.as_bytes());
    let digest = mac.finalize().into_bytes();
    Some(URL_SAFE_NO_PAD.encode(digest))
}

fn valid_key_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 32
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn decode_base64(value: &str) -> std::result::Result<Vec<u8>, ()> {
    let trimmed = value.trim_end_matches('=');
    URL_SAFE_NO_PAD
        .decode(trimmed)
        .or_else(|_| base64::engine::general_purpose::STANDARD.decode(value))
        .map_err(|_| ())
}
