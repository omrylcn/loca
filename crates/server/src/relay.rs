//! The STUN and TURN services a call's two browsers are told about, as the
//! Building's operator names them. STUN lets each learn its own public
//! address; TURN relays for the networks where no direct path exists. Loca
//! runs neither; the Building's operator
//! does (docs/self-host.md "Audio calls"), and names them here:
//!
//!   LOCA_TURN_URLS    comma-separated `stun:` / `turn:` / `turns:` addresses
//!   LOCA_TURN_SECRET  the relay's shared secret (coturn `use-auth-secret`)
//!
//! A browser never sees the secret. Each person gets a credential of their
//! own that the relay can check without asking Loca: `username = <unix
//! expiry>:<principal id>`, `credential = base64(HMAC-SHA1(secret,
//! username))`. The expiry is the end of the next twelve-hour window, so
//! every credential a person is given inside one window is the same one: the
//! relay counts its per-user quota by username, and a username per call
//! would let one person collect a quota per call. HMAC-SHA1 is what that
//! scheme is (the TURN REST API memo, and coturn); nothing else in Loca uses
//! SHA-1.
use protocol::audio::AudioIceServer;
use sha1::{Digest, Sha1};

/// The window a credential is made for. Given inside one window, it expires
/// at the end of the next: good for twelve to twenty-four hours. A relay
/// stops refreshing an allocation whose credential has expired, so twelve
/// hours is the longest call a relay is sure to carry.
const CREDENTIAL_WINDOW_SECS: u64 = 12 * 60 * 60;
const MAX_URLS: usize = 6;
const MAX_URL_LEN: usize = 255;

// Deliberately not Debug: it holds the relay's secret.
#[derive(Clone, Default)]
pub(crate) struct CallRelay {
    stun: Vec<String>,
    turn: Vec<String>,
    secret: String,
}

impl CallRelay {
    pub(crate) fn from_env() -> Self {
        Self::new(
            &std::env::var("LOCA_TURN_URLS").unwrap_or_default(),
            &std::env::var("LOCA_TURN_SECRET").unwrap_or_default(),
        )
    }

    /// Addresses that are not `stun:`/`turn:` ones are left out, and so is
    /// every relay address when there is no secret to sign for it: a relay
    /// that refuses each allocation only delays a call.
    pub(crate) fn new(urls: &str, secret: &str) -> Self {
        let secret = secret.trim().to_string();
        let mut relay = Self {
            secret,
            ..Self::default()
        };
        for url in urls.split(',').map(str::trim).filter(|u| !u.is_empty()) {
            if url.len() > MAX_URL_LEN
                || url.chars().any(|c| c.is_control() || c.is_whitespace())
                || relay.stun.len() + relay.turn.len() >= MAX_URLS
            {
                continue;
            }
            let scheme = url.split(':').next().unwrap_or("").to_ascii_lowercase();
            match scheme.as_str() {
                // `stuns:` is in the URI scheme and in no browser: one such
                // address makes a browser refuse the whole configuration.
                "stun" => relay.stun.push(url.to_string()),
                "turn" | "turns" if !relay.secret.is_empty() => relay.turn.push(url.to_string()),
                _ => {}
            }
        }
        relay
    }

    /// What the call panel tells its user: whether a call can cross networks
    /// that have no direct path.
    pub(crate) fn connectivity(&self) -> &'static str {
        if self.turn.is_empty() {
            "direct-only"
        } else {
            "relay"
        }
    }

    /// The services for one person, signed for that principal: the same
    /// credential for every call they make or answer inside one window.
    pub(crate) fn ice_servers(&self, principal_id: &str, now_secs: u64) -> Vec<AudioIceServer> {
        let mut servers = Vec::new();
        if !self.stun.is_empty() {
            servers.push(AudioIceServer {
                urls: self.stun.clone(),
                username: None,
                credential: None,
            });
        }
        if !self.turn.is_empty() {
            let expiry = (now_secs / CREDENTIAL_WINDOW_SECS + 2) * CREDENTIAL_WINDOW_SECS;
            let username = format!("{expiry}:{principal_id}");
            let credential = base64(&hmac_sha1(self.secret.as_bytes(), username.as_bytes()));
            servers.push(AudioIceServer {
                urls: self.turn.clone(),
                username: Some(username),
                credential: Some(credential),
            });
        }
        servers
    }
}

/// HMAC (RFC 2104) over SHA-1, whose block is 64 bytes.
fn hmac_sha1(key: &[u8], message: &[u8]) -> [u8; 20] {
    let mut block = [0u8; 64];
    if key.len() > block.len() {
        block[..20].copy_from_slice(&Sha1::digest(key));
    } else {
        block[..key.len()].copy_from_slice(key);
    }
    let mut inner = Sha1::new();
    inner.update(block.map(|b| b ^ 0x36));
    inner.update(message);
    let mut outer = Sha1::new();
    outer.update(block.map(|b| b ^ 0x5c));
    outer.update(inner.finalize());
    outer.finalize().into()
}

/// Standard base64 with padding (RFC 4648 §4).
fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = u32::from(chunk[0]) << 16
            | u32::from(*chunk.get(1).unwrap_or(&0)) << 8
            | u32::from(*chunk.get(2).unwrap_or(&0));
        out.push(ALPHABET[(n >> 18) as usize & 63] as char);
        out.push(ALPHABET[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 {
            ALPHABET[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            ALPHABET[n as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    #[test]
    fn hmac_sha1_matches_the_rfc_2202_vectors() {
        assert_eq!(
            hex(&hmac_sha1(&[0x0b; 20], b"Hi There")),
            "b617318655057264e28bc0b6fb378c8ef146be00"
        );
        assert_eq!(
            hex(&hmac_sha1(b"Jefe", b"what do ya want for nothing?")),
            "effcdf6ae5eb2fa2d27416d5f184df9c259a7c79"
        );
        // A key longer than the block is hashed first.
        assert_eq!(
            hex(&hmac_sha1(
                &[0xaa; 80],
                b"Test Using Larger Than Block-Size Key - Hash Key First"
            )),
            "aa4ae5e15272d00e95705637ce8a3b55ed402112"
        );
    }

    #[test]
    fn base64_pads_as_rfc_4648_does() {
        for (plain, encoded) in [
            ("", ""),
            ("f", "Zg=="),
            ("fo", "Zm8="),
            ("foo", "Zm9v"),
            ("foob", "Zm9vYg=="),
            ("fooba", "Zm9vYmE="),
            ("foobar", "Zm9vYmFy"),
        ] {
            assert_eq!(base64(plain.as_bytes()), encoded);
        }
    }

    #[test]
    fn a_credential_is_signed_per_principal_and_carries_its_expiry() {
        let relay = CallRelay::new(
            " stun:turn.example.com:3478, turn:turn.example.com:3478?transport=udp ,turns:turn.example.com:5349",
            "shared-secret",
        );
        assert_eq!(relay.connectivity(), "relay");
        let servers = relay.ice_servers("pr_alice", 1_000);
        assert_eq!(servers.len(), 2);
        assert_eq!(servers[0].urls, ["stun:turn.example.com:3478"]);
        assert!(servers[0].username.is_none() && servers[0].credential.is_none());
        assert_eq!(servers[1].urls.len(), 2);
        let username = servers[1].username.clone().unwrap();
        assert_eq!(username, format!("{}:pr_alice", 2 * CREDENTIAL_WINDOW_SECS));
        assert_eq!(
            servers[1].credential.clone().unwrap(),
            base64(&hmac_sha1(b"shared-secret", username.as_bytes()))
        );
        // Another person is another credential; another moment of the same
        // window is the same one.
        let other = relay.ice_servers("pr_bob", 1_000);
        assert_ne!(other[1].credential, servers[1].credential);
        assert_eq!(
            relay.ice_servers("pr_alice", 1_001)[1].credential,
            servers[1].credential
        );
    }

    #[test]
    fn one_credential_per_person_per_window() {
        let relay = CallRelay::new("turn:t.example.com:3478", "secret");
        let at = |now: u64| {
            relay.ice_servers("pr_alice", now)[0]
                .username
                .clone()
                .unwrap()
        };
        let window = CREDENTIAL_WINDOW_SECS;
        // Anywhere in one window: one username, valid 12 to 24 hours.
        assert_eq!(at(5 * window), at(6 * window - 1));
        assert_eq!(at(5 * window), format!("{}:pr_alice", 7 * window));
        // The next window is the next credential.
        assert_eq!(at(6 * window), format!("{}:pr_alice", 8 * window));
    }

    #[test]
    fn without_a_secret_no_relay_is_named_and_other_addresses_are_dropped() {
        let relay = CallRelay::new("stun:s.example.com:3478,turn:t.example.com:3478", "");
        assert_eq!(relay.connectivity(), "direct-only");
        let servers = relay.ice_servers("pr_alice", 0);
        assert_eq!(servers.len(), 1);
        assert_eq!(servers[0].urls, ["stun:s.example.com:3478"]);

        let none = CallRelay::new("", "secret");
        assert_eq!(none.connectivity(), "direct-only");
        assert!(none.ice_servers("pr_alice", 0).is_empty());

        let odd = CallRelay::new(
            "https://example.com, turn:has space:3478, javascript:alert(1), TURN:t.example.com:3478",
            "secret",
        );
        assert_eq!(odd.ice_servers("p", 0)[0].urls, ["TURN:t.example.com:3478"]);
        let many = CallRelay::new(&vec!["stun:s.example.com:3478"; 20].join(","), "");
        assert_eq!(many.ice_servers("p", 0)[0].urls.len(), MAX_URLS);
    }
}
