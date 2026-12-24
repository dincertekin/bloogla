//! Encrypting secrets that Bloogla stores in the database: the mail server
//! password and two-factor login keys.
//!
//! The key lives outside the database, in `data/secret.key` (created on first
//! start, readable only by Bloogla's user). A copy of the database alone, such
//! as a leaked backup, doesn't reveal the secrets.
//!
//! Keep `data/secret.key` together with your backups: without it, the mail
//! server password has to be entered again and two-factor login set up again.

use std::fmt;
use std::path::Path;
use std::sync::OnceLock;

use chacha20poly1305::aead::{Aead, Generate, KeyInit};
use chacha20poly1305::{ChaCha20Poly1305, Key, Nonce};

use crate::app::security::{from_hex, to_hex};

const KEY_FILE: &str = "data/secret.key";
/// Marks an encrypted value, so plain values written earlier still read.
const PREFIX: &str = "enc:v1:";

static CIPHER: OnceLock<ChaCha20Poly1305> = OnceLock::new();

/// Why `data/secret.key` can't be used.
#[derive(Debug)]
pub enum KeyFileError {
    Read(std::io::Error),
    Create(std::io::Error),
    Damaged,
}

impl fmt::Display for KeyFileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Read(e) => write!(f, "Could not read {KEY_FILE}: {e}"),
            Self::Create(e) => write!(f, "Could not create {KEY_FILE}: {e}"),
            Self::Damaged => write!(f, "{KEY_FILE} is damaged"),
        }
    }
}

impl std::error::Error for KeyFileError {}

/// Load the key from `data/secret.key`, creating it the first time.
pub fn init() -> Result<(), KeyFileError> {
    let path = Path::new(KEY_FILE);
    let key = if path.exists() {
        let hex = std::fs::read_to_string(path).map_err(KeyFileError::Read)?;
        from_hex(hex.trim())
            .filter(|k| k.len() == 32)
            .ok_or(KeyFileError::Damaged)?
    } else {
        let key = Key::generate().to_vec();
        write_private_file(path, &to_hex(&key)).map_err(KeyFileError::Create)?;
        tracing::info!("Created {KEY_FILE}; keep it with your backups");
        key
    };
    set_key(&key);
    Ok(())
}

#[expect(clippy::expect_used, reason = "the key was checked")]
fn set_key(key: &[u8]) {
    // `init` already checked the length, and the key in tests is 32 bytes.
    let key = Key::try_from(key).expect("the key is 32 bytes");
    let _ = CIPHER.set(ChaCha20Poly1305::new(&key));
}

/// Write a file only its owner can read.
fn write_private_file(path: &Path, contents: &str) -> std::io::Result<()> {
    use std::io::Write;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path)?.write_all(contents.as_bytes())
}

/// Encrypt a secret for storing. Empty stays empty.
#[expect(
    clippy::expect_used,
    reason = "storing a secret unencrypted would be worse than stopping"
)]
pub fn encrypt(plain: &str) -> String {
    if plain.is_empty() {
        return String::new();
    }
    let cipher = CIPHER.get().expect("secrets::init() runs at start");
    let nonce = Nonce::generate();
    let sealed = cipher
        .encrypt(&nonce, plain.as_bytes())
        .expect("encrypting in memory can't fail");
    format!("{PREFIX}{}{}", to_hex(&nonce), to_hex(&sealed))
}

/// Read a stored secret. `None` when it can't be decrypted (for example the
/// database was moved without its `data/secret.key`).
pub fn decrypt(stored: &str) -> Option<String> {
    let Some(hex) = stored.strip_prefix(PREFIX) else {
        // Written before encryption existed.
        return Some(stored.to_string());
    };
    let bytes = from_hex(hex)?;
    if bytes.len() < 12 {
        return None;
    }
    let (nonce, sealed) = bytes.split_at(12);
    let nonce = Nonce::try_from(nonce).ok()?;
    let plain = CIPHER.get()?.decrypt(&nonce, sealed).ok()?;
    String::from_utf8(plain).ok()
}

/// Read a value this program encrypted. Unlike [`decrypt`], plain text is
/// refused: for values that must not be made up, like the time a contact
/// form was opened.
pub fn decrypt_sealed(stored: &str) -> Option<String> {
    stored
        .starts_with(PREFIX)
        .then(|| decrypt(stored))
        .flatten()
}

/// Tests that store a secret use this fixed key instead of `data/secret.key`.
#[cfg(test)]
pub fn use_test_key() {
    set_key(&[7u8; 32]);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secrets_round_trip_and_detect_tampering() {
        set_key(&[7u8; 32]);
        let stored = encrypt("hunter2");
        assert!(stored.starts_with(PREFIX) && !stored.contains("hunter2"));
        assert_ne!(
            stored,
            encrypt("hunter2"),
            "each encryption uses a new nonce"
        );
        assert_eq!(decrypt(&stored).as_deref(), Some("hunter2"));
        // Changing one character breaks the authentication tag.
        let mut tampered = stored.clone();
        let last = tampered.pop().unwrap();
        tampered.push(if last == '0' { '1' } else { '0' });
        assert_eq!(decrypt(&tampered), None);
        // Values from before encryption still read; empty stays empty.
        assert_eq!(decrypt("plain").as_deref(), Some("plain"));
        assert_eq!(encrypt(""), "");
        // Written by Bloogla 1.0 (chacha20poly1305 0.10): upgrading the
        // library must not lose saved mail passwords or two-factor keys.
        let from_1_0 =
            "enc:v1:000102030405060708090a0b44009f5709e99dd94291a91186f0925b1fabe06cc78edc";
        assert_eq!(decrypt(from_1_0).as_deref(), Some("hunter2"));
    }
}
