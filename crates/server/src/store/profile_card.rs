//! A person's optional full name and profile icon, kept on the principal row
//! so they follow the person to every loca and session.
//!
//! Display only: neither is unique, neither is an address, and nothing reads
//! them to decide authority, routing, deduplication or attribution. The hub
//! validates both (`hub/profile_card.rs`) before anything is written here.

use std::collections::HashMap;

use super::notifications::{insert_notification, NewNotification, NotificationRow};
use super::{params, OptionalExtension, Store};

pub use protocol::{CardPatch, ProfileCard};

/// What the server adds to the card it carries: written into a JSON object
/// that describes the person.
pub trait CardJson {
    /// Add the card's set fields to a JSON object describing this person:
    /// with none set, the object is exactly what it was.
    fn decorate(&self, object: &mut serde_json::Value);
}

impl CardJson for ProfileCard {
    fn decorate(&self, object: &mut serde_json::Value) {
        let Some(fields) = object.as_object_mut() else {
            return;
        };
        for (name, value) in self.fields() {
            if let Some(value) = value {
                fields.insert(name.into(), value.into());
            }
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum ProfileCardError {
    /// The body is not an object of `full_name` / `icon`, or a value is refused.
    Invalid(String),
    /// No active principal answers to the caller (revoked between the
    /// authority check and the write).
    NoProfile,
    /// No persistent store, or the write failed.
    Storage,
}

/// One person told that someone else set or cleared a card or picture:
/// whom, and what they read.
pub struct CardTold {
    pub to: String,
    pub title: String,
    pub body: String,
}

/// The notices of one write by someone else, written in the same
/// transaction as the write.
pub struct CardNotice {
    pub by_principal: String,
    pub by_name: String,
    /// The audience as stored (JSON text).
    pub audience: String,
    pub at: u64,
    pub told: Vec<CardTold>,
}

/// What makes a write's notices from the fields it changed, read inside
/// its transaction; `None` for one's own write, which tells no one.
pub type CardTeller<'t> = Option<&'t dyn Fn(&[&'static str]) -> CardNotice>;

/// A card or picture write: the card as stored, whether it changed
/// anything, and each notice written with its one recipient.
pub struct CardWritten {
    pub card: ProfileCard,
    pub changed: bool,
    pub told: Vec<(String, NotificationRow)>,
}

/// Write the notices `teller` makes for `changed` inside the caller's
/// transaction: none when nothing changed or nobody is told.
pub(super) fn tell_in(
    tx: &rusqlite::Transaction<'_>,
    teller: CardTeller<'_>,
    changed: &[&'static str],
) -> rusqlite::Result<Vec<(String, NotificationRow)>> {
    let Some(teller) = teller.filter(|_| !changed.is_empty()) else {
        return Ok(Vec::new());
    };
    let notice = teller(changed);
    notice
        .told
        .iter()
        .map(|told| {
            let row = insert_notification(
                tx,
                &NewNotification {
                    sender_principal: &notice.by_principal,
                    sender_name: &notice.by_name,
                    audience: &notice.audience,
                    title: &told.title,
                    body: &told.body,
                    created_at: notice.at,
                },
                std::slice::from_ref(&told.to),
            )?;
            Ok((told.to.clone(), row))
        })
        .collect()
}

/// The card of `principal_id` as the transaction sees it.
pub(super) fn card_of(
    tx: &rusqlite::Transaction<'_>,
    principal_id: &str,
) -> rusqlite::Result<ProfileCard> {
    tx.query_row(
        &format!("SELECT {} FROM principals WHERE id = ?1", card_columns()),
        params![principal_id],
        |row| card_at(row, 0),
    )
}

/// The card columns, in the order every query here selects them: each
/// field's column is its name (`ProfileCard::FIELDS`).
pub(super) fn card_columns() -> String {
    ProfileCard::FIELDS.join(", ")
}

/// Rows with at least one card field set.
fn any_card_field() -> String {
    ProfileCard::FIELDS
        .iter()
        .map(|column| format!("{column} IS NOT NULL"))
        .collect::<Vec<_>>()
        .join(" OR ")
}

/// Add the card's columns to an older `principals` table, one per field in
/// `ProfileCard::FIELDS` order (each a no-op once present), and the
/// picture's: who set it (a principal id, never a name: names are reused
/// after a revoke) and the index its lookup by sha reads; a picture whose
/// file is gone is forgotten (`forget_lost_pictures`).
pub(super) fn add_card_columns(conn: &rusqlite::Connection) -> rusqlite::Result<()> {
    for column in ProfileCard::FIELDS {
        super::add_column(conn, "principals", &format!("{column} TEXT"))?;
    }
    super::add_column(conn, "principals", "picture_set_by TEXT")?;
    conn.execute(
        "CREATE INDEX IF NOT EXISTS principals_picture ON principals(picture)",
        [],
    )?;
    super::profile_picture::forget_lost_pictures(conn)
}

pub(super) fn card_at(row: &rusqlite::Row<'_>, first: usize) -> rusqlite::Result<ProfileCard> {
    let mut card = ProfileCard::default();
    for (at, name) in ProfileCard::FIELDS.iter().enumerate() {
        let value = row
            .get::<_, Option<String>>(first + at)?
            .filter(|value| !value.is_empty());
        if let Some(field) = card.field_mut(name) {
            *field = value;
        }
    }
    Ok(card)
}

impl Store {
    /// The principal's card; empty when none is set or nothing is stored.
    pub fn profile_card(&self, principal_id: &str) -> ProfileCard {
        let Some(c) = self.conn() else {
            return ProfileCard::default();
        };
        c.query_row(
            &format!(
                "SELECT {} FROM principals WHERE id = ?1 AND disabled_at IS NULL",
                card_columns()
            ),
            params![principal_id],
            |row| card_at(row, 0),
        )
        .optional()
        .ok()
        .flatten()
        .unwrap_or_default()
    }

    /// Every active person's card, keyed by principal id. Only people with
    /// a card are listed.
    pub fn profile_cards_by_principal(&self) -> HashMap<String, ProfileCard> {
        let Some(c) = self.conn() else {
            return HashMap::new();
        };
        let Ok(mut statement) = c.prepare(&format!(
            "SELECT id, {} FROM principals WHERE disabled_at IS NULL AND ({})",
            card_columns(),
            any_card_field()
        )) else {
            return HashMap::new();
        };
        let Ok(rows) =
            statement.query_map([], |row| Ok((row.get::<_, String>(0)?, card_at(row, 1)?)))
        else {
            return HashMap::new();
        };
        rows.flatten()
            .filter(|(_, card)| !card.is_empty())
            .collect()
    }

    /// Every active person by the `@name` they wear now: their principal id
    /// and card (empty when none is set). A name two active principals share
    /// (rows older than the one-name rule) is left out, so no row is ever
    /// given the wrong person's id or card.
    pub fn people_by_name(&self) -> HashMap<String, (String, ProfileCard)> {
        let Some(c) = self.conn() else {
            return HashMap::new();
        };
        let Ok(mut statement) = c.prepare(&format!(
            "SELECT display_name, id, {},
                    (SELECT COUNT(*) FROM principals other
                      WHERE other.display_name = principals.display_name
                        AND other.disabled_at IS NULL)
               FROM principals
              WHERE disabled_at IS NULL",
            card_columns()
        )) else {
            return HashMap::new();
        };
        let Ok(rows) = statement.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                card_at(row, 2)?,
                row.get::<_, i64>(2 + ProfileCard::FIELDS.len())?,
            ))
        }) else {
            return HashMap::new();
        };
        rows.flatten()
            .filter(|(_, _, _, wearers)| *wearers == 1)
            .map(|(name, id, card, _)| (name, (id, card)))
            .collect()
    }

    /// Write the given fields of an active principal's card (`Some(None)`
    /// clears one, `None` leaves it) and return the card as stored, in one
    /// transaction so two partial writes cannot interleave.
    pub fn set_profile_card(
        &self,
        principal_id: &str,
        patch: &CardPatch<'_>,
    ) -> Result<ProfileCard, ProfileCardError> {
        self.write_profile_card(principal_id, patch, None)
            .map(|written| written.card)
    }

    /// `set_profile_card`, writing only the fields whose value differs from
    /// the stored one; with `teller` (someone else wrote the card) the
    /// notices name those fields and are written in the same transaction. A
    /// write that changes nothing writes nothing and tells no one.
    pub(crate) fn write_profile_card(
        &self,
        principal_id: &str,
        patch: &CardPatch<'_>,
        teller: CardTeller<'_>,
    ) -> Result<CardWritten, ProfileCardError> {
        let Some(mut c) = self.conn() else {
            return Err(ProfileCardError::Storage);
        };
        let mut write = || -> rusqlite::Result<Option<CardWritten>> {
            let tx = c.transaction()?;
            let active = tx
                .query_row(
                    "SELECT 1 FROM principals WHERE id = ?1 AND disabled_at IS NULL",
                    params![principal_id],
                    |_| Ok(()),
                )
                .optional()?;
            if active.is_none() {
                return Ok(None);
            }
            // Both in `ProfileCard::FIELDS` order: a field is written when
            // the body sets it to something other than what is stored.
            let stored = card_of(&tx, principal_id)?;
            let changed: Vec<(&'static str, Option<&str>)> = patch
                .fields()
                .zip(stored.fields())
                .filter_map(|((column, value), (_, now))| {
                    value
                        .filter(|value| *value != now)
                        .map(|value| (column, value))
                })
                .collect();
            // Column names are the card's own field names, never taken from the body.
            for (column, value) in &changed {
                tx.execute(
                    &format!("UPDATE principals SET {column} = ?2 WHERE id = ?1"),
                    params![principal_id, value],
                )?;
            }
            let names: Vec<&'static str> = changed.iter().map(|(column, _)| *column).collect();
            let told = tell_in(&tx, teller, &names)?;
            let card = card_of(&tx, principal_id)?;
            tx.commit()?;
            Ok(Some(CardWritten {
                card,
                changed: !names.is_empty(),
                told,
            }))
        };
        match write() {
            Ok(Some(written)) => Ok(written),
            Ok(None) => Err(ProfileCardError::NoProfile),
            Err(error) => {
                tracing::error!(%error, "profile card could not be saved");
                Err(ProfileCardError::Storage)
            }
        }
    }
}
