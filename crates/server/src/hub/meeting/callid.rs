//! A meeting's media call id: opaque to media, yet this server can read back its loca, start and starter's rank after a restart.
//!
//! The id is `m1-<nonce>-<started_at>-<mac>`: the mac is HMAC-SHA256, keyed
//! by a key derived from the Building's root key, over the nonce, the start,
//! the starter's rank and the loca. Media sees a random nonce, a time it
//! knows anyway (it was told to open the call then) and a mac: never a loca,
//! and two meetings of one loca share nothing. This server finds the loca by
//! computing the mac for each loca it holds and each rank, so nothing about
//! a meeting needs to be stored for a restart to find it again.
//!
//! Two keys are derived from the root key, HKDF-style (an extract with a
//! fixed salt, then one expand block per fixed label): one seals call ids,
//! the other makes the key a page proves its seat with. A changed root key
//! reads no earlier call id: a restart then closes those meetings, logging
//! one line each (`link.rs`).
use sha2::{Digest, Sha256};

use protocol::media::CallId;

use super::types::Adopted;

const SALT: &[u8] = b"loca meeting keys";
const CALL_LABEL: &[u8] = b"call id v1";
const SEAT_LABEL: &[u8] = b"seat key v1";
const MAC_BYTES: usize = 16;
const BLOCK: usize = 64;

/// The keys call ids are sealed with and seat keys are made with.
#[derive(Clone)]
pub(crate) struct CallKey {
    call: [u8; 32],
    seat: [u8; 32],
}

impl Default for CallKey {
    /// The key of a Building with no root key (an open sandbox).
    fn default() -> Self {
        Self::from_root("")
    }
}

impl CallKey {
    /// Derived from the Building's root key, so the same Building reads its
    /// own ids after a restart; a changed root key reads none of them.
    pub(crate) fn from_root(root: &str) -> Self {
        let prk = hmac_sha256(&key_block(SALT), root.as_bytes());
        let expand = |label: &[u8]| {
            let mut info = label.to_vec();
            info.push(1);
            hmac_sha256(&key_block(&prk), &info)
        };
        Self {
            call: expand(CALL_LABEL),
            seat: expand(SEAT_LABEL),
        }
    }

    /// A new call id for a meeting starting now in `room`.
    pub(crate) fn seal(&self, room: &str, started_at: u64, rank: u8) -> CallId {
        let nonce = format!("{:012x}", rand::random::<u64>() >> 16);
        let mac = self.mac(&nonce, started_at, rank, room);
        CallId(format!("m1-{nonce}-{started_at}-{mac}"))
    }

    /// The loca, start and rank `call` was sealed for, among `rooms`.
    pub(crate) fn open<'a>(
        &self,
        call: &CallId,
        rooms: impl IntoIterator<Item = &'a str>,
    ) -> Option<Adopted> {
        let mut parts = call.0.split('-');
        let (Some("m1"), Some(nonce), Some(started), Some(mac), None) = (
            parts.next(),
            parts.next(),
            parts.next(),
            parts.next(),
            parts.next(),
        ) else {
            return None;
        };
        let started_at: u64 = started.parse().ok()?;
        // One spelling of a start: no sign, no leading zero.
        if started != started_at.to_string() || nonce.len() != 12 || mac.len() != 2 * MAC_BYTES {
            return None;
        }
        for room in rooms {
            for rank in 0..=3 {
                if same(&self.mac(nonce, started_at, rank, room), mac) {
                    return Some(Adopted {
                        room: room.to_string(),
                        started_at,
                        started_by_rank: rank,
                        evicted: Default::default(),
                        evictions_unread: false,
                    });
                }
            }
        }
        None
    }

    /// The key a page proves its seat with: bound to this call, this seat,
    /// this person and this page.
    pub(crate) fn seat_key(&self, call: &CallId, seat: u8, principal: &str, conn: &str) -> String {
        // Each field is length-prefixed: no field's characters can shift a boundary.
        let message = format!(
            "{}:{call}|{seat}|{}:{principal}|{}:{conn}",
            call.0.len(),
            principal.len(),
            conn.len()
        );
        hex(&hmac_sha256(&key_block(&self.seat), message.as_bytes()))
    }

    /// Whether `key` is `seat_key` of these, compared in full.
    pub(crate) fn proves_seat(
        &self,
        key: &str,
        call: &CallId,
        seat: u8,
        principal: &str,
        conn: &str,
    ) -> bool {
        same(&self.seat_key(call, seat, principal, conn), key)
    }

    fn mac(&self, nonce: &str, started_at: u64, rank: u8, room: &str) -> String {
        let message = format!("{nonce}|{started_at}|{rank}|{room}");
        hex(&hmac_sha256(&key_block(&self.call), message.as_bytes()))
    }
}

/// The first [`MAC_BYTES`] of a mac, as hex.
/// A call id as a log line names it: `m1-` and its random nonce, which
/// tells an operator one call from another and reads nothing sealed.
pub(crate) fn log_name(call: &CallId) -> &str {
    call.0.get(..15).unwrap_or("m1-?")
}

fn hex(mac: &[u8; 32]) -> String {
    mac[..MAC_BYTES]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// A key of at most one block, zero-padded, as HMAC takes it.
fn key_block(key: &[u8]) -> [u8; BLOCK] {
    let mut block = [0u8; BLOCK];
    block[..key.len()].copy_from_slice(key);
    block
}

/// RFC 2104 over SHA-256.
fn hmac_sha256(block: &[u8; BLOCK], message: &[u8]) -> [u8; 32] {
    let pad = |byte: u8| block.map(|k| k ^ byte);
    let mut inner = Sha256::new();
    inner.update(pad(0x36));
    inner.update(message);
    let mut outer = Sha256::new();
    outer.update(pad(0x5c));
    outer.update(inner.finalize());
    outer.finalize().into()
}

/// Equal strings, compared without stopping at the first difference.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len()
        && a.bytes()
            .zip(b.bytes())
            .fold(0u8, |acc, (x, y)| acc | (x ^ y))
            == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    #[test]
    fn hmac_matches_rfc_4231_case_2_shape() {
        // RFC 4231 test case 2 uses a 4-byte key; ours are always 32 bytes,
        // so check against the same construction with the key zero-padded,
        // which HMAC defines as identical.
        let mut key = [0u8; 32];
        key[..4].copy_from_slice(b"Jefe");
        assert_eq!(
            hex(&hmac_sha256(
                &key_block(&key),
                b"what do ya want for nothing?"
            )),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
    }

    #[test]
    fn a_sealed_id_names_its_loca_start_and_rank_and_nothing_else_reads_it() {
        let key = CallKey::from_root("meeting-unit-root");
        let call = key.seal("desk", 1_700_000_000_123, 2);
        assert!(!call.0.contains("desk"));
        assert!(call.is_valid(), "media takes it: {call}");
        // Starts up to the year 9999 fit media's 64 bytes.
        let far = key.seal("desk", 253_402_300_799_999, 3);
        assert!(
            far.is_valid() && far.0.len() <= protocol::media::MAX_CALL_ID_BYTES,
            "{far}"
        );
        let rooms = ["loft", "desk", "cellar"];
        assert_eq!(
            key.open(&call, rooms),
            Some(Adopted {
                room: "desk".into(),
                started_at: 1_700_000_000_123,
                started_by_rank: 2,
                evicted: Default::default(),
                evictions_unread: false,
            })
        );
        assert_eq!(
            key.open(&call, ["loft", "cellar"]),
            None,
            "a loca it was not sealed for"
        );
        assert_eq!(
            CallKey::from_root("another-root").open(&call, rooms),
            None,
            "another key"
        );
        let second = key.seal("desk", 1_700_000_000_123, 2);
        assert_ne!(call, second, "two meetings of one loca share nothing");
        let forged = CallId(call.0.replacen("1700000000123", "1700000000124", 1));
        assert_eq!(key.open(&forged, rooms), None, "a changed start");
        for bad in [
            "",
            "m1",
            "m2-0123456789abcdef-1-00",
            "m1-x-1-y",
            "m1-0123456789abcdef-1-00-extra",
        ] {
            assert_eq!(key.open(&CallId(bad.into()), rooms), None, "{bad}");
        }
    }

    /// Every rank a meeting can be started with opens again after a
    /// restart, 0 (anyone, contract item 14) included.
    #[test]
    fn every_starting_rank_opens() {
        let key = CallKey::from_root("root");
        for rank in 0..=3u8 {
            let call = key.seal("desk", 1_700_000_000_123, rank);
            assert_eq!(
                key.open(&call, ["desk"]).map(|a| a.started_by_rank),
                Some(rank)
            );
        }
    }

    #[test]
    fn a_start_has_one_spelling() {
        let key = CallKey::from_root("meeting-unit-root");
        let call = key.seal("desk", 1_700_000_000_123, 1);
        for spelling in ["+1700000000123", "01700000000123"] {
            let other = CallId(call.0.replacen("1700000000123", spelling, 1));
            assert_eq!(key.open(&other, ["desk"]), None, "{spelling}");
        }
        assert!(key.open(&call, ["desk"]).is_some());
    }

    #[test]
    fn a_seat_key_binds_each_field_and_is_not_a_call_mac() {
        let key = CallKey::from_root("meeting-unit-root");
        let call = CallId("m1-abc".into());
        let base = key.seat_key(&call, 2, "ab", "c");
        assert_ne!(
            base,
            key.seat_key(&call, 2, "a", "bc"),
            "a boundary cannot move"
        );
        assert_ne!(
            key.seat_key(&call, 2, "a|b", "c"),
            key.seat_key(&call, 2, "a", "b|c"),
            "a separator inside a field cannot move a boundary"
        );
        assert_ne!(base, key.seat_key(&call, 3, "ab", "c"));
        assert_ne!(base, key.seat_key(&CallId("m1-abd".into()), 2, "ab", "c"));
        assert_ne!(
            base,
            CallKey::from_root("another-root").seat_key(&call, 2, "ab", "c")
        );
        assert!(key.proves_seat(&base, &call, 2, "ab", "c"));
        assert!(!key.proves_seat(&base[1..], &call, 2, "ab", "c"));
        // The seat key and the call mac are made with different keys.
        assert_ne!(hex_of(&key.seat), hex_of(&key.call));
    }

    fn hex_of(bytes: &[u8; 32]) -> String {
        hex(bytes)
    }
}
