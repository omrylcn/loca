//! A fault the tests inject into one seat's handling: a packet whose payload is the poison panics there.

/// The payload that makes the seat that sent it panic while media handles it.
pub(crate) const POISON: &[u8] = b"loca-media test poison";

pub(crate) fn panic_on_poison(payload: &[u8]) {
    assert!(
        payload != POISON,
        "a poisoned packet reached the seat's handling"
    );
}
