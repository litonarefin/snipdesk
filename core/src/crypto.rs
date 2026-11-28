//! Password protection for the library and exports.
//! Format: `XTENC1` | 16-byte salt | 12-byte nonce | ChaCha20-Poly1305 ciphertext. Key = Argon2id(password, salt).

use argon2::Argon2;
use chacha20poly1305::aead::{Aead, AeadCore, KeyInit, OsRng, rand_core::RngCore};
use chacha20poly1305::{ChaCha20Poly1305, Key, Nonce};

const MAGIC: &[u8] = b"XTENC1";
const SALT_LEN: usize = 16;
const NONCE_LEN: usize = 12;
const TAG_LEN: usize = 16;

pub fn is_encrypted(bytes: &[u8]) -> bool {
    bytes.starts_with(MAGIC)
}

fn derive_key(password: &str, salt: &[u8]) -> Result<Key, String> {
    let mut key = [0u8; 32];
    Argon2::default()
        .hash_password_into(password.as_bytes(), salt, &mut key)
        .map_err(|e| format!("Couldn't derive key: {e}"))?;
    Ok(Key::from(key))
}

pub fn encrypt(plain: &[u8], password: &str) -> Result<Vec<u8>, String> {
    if password.is_empty() {
        return Err("The password can't be empty.".into());
    }
    let mut salt = [0u8; SALT_LEN];
    OsRng.fill_bytes(&mut salt);
    let nonce = ChaCha20Poly1305::generate_nonce(&mut OsRng);
    let cipher = ChaCha20Poly1305::new(&derive_key(password, &salt)?);
    let sealed = cipher.encrypt(&nonce, plain).map_err(|_| "Encryption failed.".to_string())?;
    Ok([MAGIC, &salt, nonce.as_slice(), &sealed].concat())
}

pub fn decrypt(bytes: &[u8], password: &str) -> Result<Vec<u8>, String> {
    let rest = bytes.strip_prefix(MAGIC).ok_or("This file is not encrypted.")?;
    if rest.len() < SALT_LEN + NONCE_LEN + TAG_LEN {
        return Err("The encrypted file is damaged.".into());
    }
    let (salt, rest) = rest.split_at(SALT_LEN);
    let (nonce, sealed) = rest.split_at(NONCE_LEN);
    let cipher = ChaCha20Poly1305::new(&derive_key(password, salt)?);
    cipher.decrypt(Nonce::from_slice(nonce), sealed).map_err(|_| "The password is incorrect.".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_wrong_password() {
        let sealed = encrypt(b"secret snippets", "hunter2").unwrap();
        assert!(is_encrypted(&sealed));
        assert_eq!(decrypt(&sealed, "hunter2").unwrap(), b"secret snippets");
        assert_eq!(decrypt(&sealed, "nope").unwrap_err(), "The password is incorrect.");
        assert_ne!(encrypt(b"x", "pw").unwrap(), encrypt(b"x", "pw").unwrap()); // fresh salt + nonce
        assert!(encrypt(b"x", "").is_err());
        assert!(decrypt(b"XTENC1short", "pw").is_err());
    }

    #[test]
    fn short_data_is_reported_as_damaged_not_wrong_password() {
        let short = [MAGIC, &[0u8; SALT_LEN + NONCE_LEN + 5]].concat();
        assert_eq!(decrypt(&short, "pw").unwrap_err(), "The encrypted file is damaged.");
    }
}
