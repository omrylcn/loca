//! The Outbox model's key sealed at rest (SEC-12): XChaCha20-Poly1305 under a key derived from the root key, bound to the model's origin.
//!
//! The database and its backups hold only the sealed bytes, their nonce and
//! the salt. The sealing key is derived from `ADMIN_TOKEN` (`rootkey::derive`
//! with the salt), which lives in the server's environment only: a copy of
//! the database opened elsewhere, or under another root key, cannot open it,
//! and the model then waits for the Master to enter the key again. The
//! model's origin (scheme, host and port) is bound to the seal as associated
//! data: a key sealed for one origin never opens for another, so it is never
//! sent anywhere but where the Master saved it for. Nothing here logs,
//! formats or returns the key except `open`, whose one caller puts it in the
//! model call's `Authorization` header.

use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use rand::Rng;

use crate::rootkey::derive;
use crate::store::outbox::model::SealedKey;

/// What the derived key is for, so no other use of the root key meets it.
const INFO: &[u8] = b"loca outbox model key v1";
/// Bound to every sealed key with its origin, so the bytes are not taken
/// for anything else, nor for another address.
const AAD: &str = "loca-outbox-model-key";

/// The model's key, held only as long as one call needs it. Its `Debug`
/// says nothing of it.
pub struct ModelKey(String);

impl std::fmt::Debug for ModelKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ModelKey(…)")
    }
}

impl ModelKey {
    /// The header value of the model call; its only use.
    pub fn bearer(&self) -> String {
        format!("Bearer {}", self.0)
    }
}

fn aad(origin: &str) -> Vec<u8> {
    format!("{AAD}\n{origin}").into_bytes()
}

fn cipher(root: &str, salt: &[u8]) -> XChaCha20Poly1305 {
    let key = derive(salt, root.as_bytes(), INFO);
    XChaCha20Poly1305::new((&key).into())
}

/// Seal `key` under `root` for the model at `origin`, with a fresh salt and
/// nonce. `None` without a root key: there is nothing to seal under.
pub fn seal(root: &str, key: &str, origin: &str) -> Option<SealedKey> {
    if root.is_empty() {
        return None;
    }
    let mut salt = [0u8; 16];
    let mut nonce = [0u8; 24];
    rand::rng().fill_bytes(&mut salt);
    rand::rng().fill_bytes(&mut nonce);
    let sealed = cipher(root, &salt)
        .encrypt(
            &XNonce::from(nonce),
            Payload {
                msg: key.as_bytes(),
                aad: &aad(origin),
            },
        )
        .ok()?;
    Some(SealedKey {
        sealed,
        nonce: nonce.to_vec(),
        salt: salt.to_vec(),
    })
}

/// Open a sealed key under `root` for the model at `origin`; `None` when it
/// does not open (another root key, another Building's copy, another
/// origin, damaged bytes).
pub fn open(root: &str, sealed: &SealedKey, origin: &str) -> Option<ModelKey> {
    if root.is_empty() {
        return None;
    }
    let nonce: [u8; 24] = sealed.nonce.as_slice().try_into().ok()?;
    let bytes = cipher(root, &sealed.salt)
        .decrypt(
            &XNonce::from(nonce),
            Payload {
                msg: &sealed.sealed,
                aad: &aad(origin),
            },
        )
        .ok()?;
    String::from_utf8(bytes).ok().map(ModelKey)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sealed_key_opens_under_its_root_and_origin_only_and_never_shows_itself() {
        let key = format!("{}-{}", "sk-or", "v1-made-up-for-the-test");
        let here = "https://models.example.test:443";
        let sealed = seal("root-one", &key, here).unwrap();
        assert!(!sealed
            .sealed
            .windows(key.len())
            .any(|w| w == key.as_bytes()));
        let opened = open("root-one", &sealed, here).unwrap();
        assert_eq!(opened.bearer(), format!("Bearer {key}"));
        assert!(!format!("{opened:?}").contains(&key));
        assert!(
            open("root-two", &sealed, here).is_none(),
            "another root key"
        );
        assert!(
            open("root-one", &sealed, "https://elsewhere.example.test:443").is_none(),
            "another host"
        );
        assert!(
            open("root-one", &sealed, "https://models.example.test:8443").is_none(),
            "another port"
        );
        let mut damaged = sealed.clone();
        damaged.sealed[0] ^= 1;
        assert!(open("root-one", &damaged, here).is_none(), "damaged bytes");
        assert!(seal("", &key, here).is_none(), "no root key, no seal");
    }

    /// A database keeps its sealed key across upgrades: this one was sealed
    /// by 0.40.0 (chacha20poly1305 0.10) and must open under every later
    /// version of the libraries, or the Master would have to enter it again.
    #[test]
    fn a_key_sealed_by_an_earlier_release_still_opens() {
        let sealed = SealedKey {
            sealed: vec![
                167, 202, 38, 249, 154, 85, 126, 112, 224, 111, 76, 248, 75, 89, 97, 177, 69, 234,
                64, 165, 156, 234, 248, 167, 17, 37, 192, 23, 117, 183, 212, 29, 196,
            ],
            nonce: vec![
                223, 65, 91, 250, 52, 196, 16, 114, 226, 228, 231, 87, 246, 167, 249, 78, 185, 132,
                87, 35, 21, 201, 66, 243,
            ],
            salt: vec![
                216, 62, 196, 41, 249, 254, 151, 91, 229, 106, 235, 94, 103, 120, 196, 10,
            ],
        };
        let opened = open("root-one", &sealed, "https://models.example.test:443").unwrap();
        assert_eq!(opened.bearer(), "Bearer made-up-model-key");
        for nonce in [&sealed.nonce[..23], &[]] {
            let short = SealedKey {
                nonce: nonce.to_vec(),
                ..sealed.clone()
            };
            assert!(
                open("root-one", &short, "https://models.example.test:443").is_none(),
                "a nonce of {} bytes",
                nonce.len()
            );
        }
    }
}
