//! A person's optional full name, About line and profile icon: what they are
//! shown as, never who they are. The `@name` stays the one unique, ASCII,
//! addressable name; nothing here is read for authority, routing,
//! deduplication or attribution. See `docs/concepts.md` "Full name and
//! profile icon".

use std::collections::HashMap;

use protocol::{Member, ServerFrame};

use super::{is_address_word, Hub, RequestAuthority, RESERVED_NAMES};

pub(crate) mod picture;
pub(crate) mod seats;
pub(crate) mod writers;
use crate::store::{CardPatch, ProfileCard, ProfileCardError};
use crate::sync::RecoverMutex;
use writers::{CardDeed, CardRefusal, Telling};

/// The profile icons, drawn by the clients in the app's own line style. A
/// closed list. A card's one uploaded picture, stored by the Building, is
/// apart from it (`picture.rs`); still no URLs, no emoji, no SVG.
/// Values are only ever added: a stored icon keeps meaning what it meant.
/// None is a loca's icon (`protocol::LOCA_ICONS`), so a person and a loca
/// are never drawn alike.
/// `initials` is drawn from the person's own full name (or `@name`).
pub const PROFILE_ICONS: &[&str] = &[
    "dot",
    "ring",
    "square",
    "diamond",
    "triangle",
    "hexagon",
    "star",
    "spark",
    "leaf",
    "wave",
    "moon",
    "sun",
    "initials",
    "laptop",
    "glasses",
    "coffee",
    "headphones",
    "umbrella",
    "bicycle",
    "cat",
    "fox",
    "owl",
    "bird",
    "fish",
    "turtle",
    "mountain",
    "tree",
    "flower",
    "planet",
    "bolt",
    "drop",
];

/// The avatar's background colours, by name; each client draws its own
/// shade. Absent is "no colour": the icon alone, in the text colour.
pub const AVATAR_COLORS: &[&str] = &[
    "teal", "green", "lime", "sky", "blue", "indigo", "violet", "plum", "rose", "red", "orange",
    "amber", "sand", "slate",
];

/// The avatar's outline. Absent reads as `circle`.
pub const AVATAR_SHAPES: &[&str] = &["circle", "rounded", "square", "hexagon"];

/// Longest full name, in characters (Unicode scalar values) after trimming.
pub const FULL_NAME_MAX_CHARS: usize = 64;

/// Punctuation personal names use: apostrophes, hyphens, the full stop and
/// the two middle dots (Catalan `l·l`, Japanese `・`).
fn name_punctuation(c: char) -> bool {
    matches!(
        c,
        '\'' | '\u{2019}' | '-' | '\u{2010}' | '.' | '\u{00B7}' | '\u{30FB}'
    )
}

/// Characters that change direction or are not seen: they could make one
/// string look like another, or move the text around it.
pub(super) fn bidi_control(c: char) -> bool {
    matches!(c, '\u{061C}' | '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')
}

pub(super) fn invisible(c: char) -> bool {
    matches!(
        c,
        '\u{00AD}'
            | '\u{034F}'
            | '\u{115F}'
            | '\u{1160}'
            | '\u{17B4}'
            | '\u{17B5}'
            | '\u{180B}'..='\u{180F}'
            | '\u{200B}'..='\u{200D}'
            | '\u{2060}'..='\u{2064}'
            | '\u{206A}'..='\u{206F}'
            | '\u{3164}'
            | '\u{FE00}'..='\u{FE0F}'
            | '\u{FEFF}'
            | '\u{FFA0}'
            | '\u{E0000}'..='\u{E0FFF}'
    )
}

fn line_break(c: char) -> bool {
    matches!(
        c,
        '\n' | '\r' | '\u{000B}' | '\u{000C}' | '\u{0085}' | '\u{2028}' | '\u{2029}'
    )
}

/// A combining accent from the basic block, for names typed decomposed
/// (`O` + `\u{308}`). At most two may follow one letter.
fn combining_accent(c: char) -> bool {
    matches!(c, '\u{0300}'..='\u{036F}') && c != '\u{034F}'
}

/// Validate a full name. `Ok(None)` clears it (empty, or only spaces).
///
/// Allowed: Unicode letters, combining accents (two per letter at most),
/// single spaces between words, and `' ’ - ‐ . · ・`; at least one letter;
/// at most `FULL_NAME_MAX_CHARS` characters. Runs of spaces become one.
/// Refused, each with its own reason: line breaks and control characters,
/// direction controls, invisible characters, `@` (a full name is never an
/// address), digits, symbols and emoji, and a name that reads as a rank or
/// title word (`RESERVED_NAMES`, `@all`) once case, spaces and punctuation
/// are set aside, because those words are what the clients print as badges.
pub(crate) fn validate_full_name(raw: &str) -> Result<Option<String>, String> {
    let mut name = String::new();
    let mut letters = 0usize;
    let mut accents_in_a_row = 0usize;
    let mut previous_letter = false;
    for c in raw.chars() {
        if line_break(c) {
            return Err("a full name is one line: line breaks are not allowed".into());
        }
        if c.is_control() {
            return Err("a full name holds no control characters".into());
        }
        if bidi_control(c) {
            return Err("a full name holds no direction-control characters".into());
        }
        if invisible(c) {
            return Err("a full name holds no invisible characters".into());
        }
        if c == '@' {
            return Err("a full name is not an address: '@' is not allowed".into());
        }
        if c == ' ' {
            if !name.is_empty() && !name.ends_with(' ') {
                name.push(' ');
            }
            accents_in_a_row = 0;
            previous_letter = false;
            continue;
        }
        if combining_accent(c) {
            accents_in_a_row += 1;
            if !previous_letter || accents_in_a_row > 2 {
                return Err("an accent must follow a letter, two at most".into());
            }
            name.push(c);
            continue;
        }
        accents_in_a_row = 0;
        if c.is_alphabetic() {
            letters += 1;
            previous_letter = true;
            name.push(c);
        } else if name_punctuation(c) {
            previous_letter = false;
            name.push(c);
        } else if c.is_whitespace() {
            return Err("a full name uses plain spaces only".into());
        } else {
            return Err(
                "a full name holds letters, spaces and ' - . only (no digits, symbols or emoji)"
                    .into(),
            );
        }
    }
    let name = name.trim_end().to_string();
    if name.is_empty() {
        return Ok(None);
    }
    if letters == 0 {
        return Err("a full name needs at least one letter".into());
    }
    if name.chars().count() > FULL_NAME_MAX_CHARS {
        return Err(format!(
            "a full name is at most {FULL_NAME_MAX_CHARS} characters"
        ));
    }
    let word: String = name.chars().filter(|c| c.is_alphabetic()).collect();
    let folded = crate::store::search_fold(&word);
    if RESERVED_NAMES.contains(&folded.as_str()) || is_address_word(&folded) {
        return Err(
            "that word is a rank or title, not a full name — use the person's own name".into(),
        );
    }
    Ok(Some(name))
}

/// The invisible characters an emoji is made of: the zero-width joiner and
/// the text and emoji presentation selectors.
pub(super) fn emoji_joiner(c: char) -> bool {
    matches!(c, '\u{200D}' | '\u{FE0E}' | '\u{FE0F}')
}

/// Longest About, in characters (Unicode scalar values) after trimming.
pub const ABOUT_MAX_CHARS: usize = 140;

/// Validate an About: one line of plain text. `Ok(None)` clears it (empty,
/// or only spaces).
///
/// Line breaks, tabs and every run of white space become one space, and the
/// ends are trimmed, so a pasted paragraph reads as one line; at most
/// `ABOUT_MAX_CHARS` characters remain. Refused: other control characters,
/// direction controls, which could move the text around it, and invisible
/// characters (`invisible`), which could carry words a reader of the card
/// cannot see to an agent that reads it as text; only the joiner and the
/// presentation selectors emoji are made of are kept. Anything else is kept
/// as typed (emoji, `@`, any script): clients set it as text, and nothing
/// reads it for authority, routing or a mention.
pub(crate) fn validate_about(raw: &str) -> Result<Option<String>, String> {
    let mut about = String::new();
    for c in raw.chars() {
        if c.is_whitespace() || line_break(c) {
            if !about.is_empty() && !about.ends_with(' ') {
                about.push(' ');
            }
            continue;
        }
        if c.is_control() {
            return Err("About holds no control characters".into());
        }
        if bidi_control(c) {
            return Err("About holds no direction-control characters".into());
        }
        if invisible(c) && !emoji_joiner(c) {
            return Err(
                "About holds no invisible characters (zero-width, tag or byte-order marks)".into(),
            );
        }
        about.push(c);
    }
    let about = about.trim_end();
    if about.is_empty() {
        return Ok(None);
    }
    let count = about.chars().count();
    if count > ABOUT_MAX_CHARS {
        return Err(format!(
            "About is one line of at most {ABOUT_MAX_CHARS} characters; this one has {count}"
        ));
    }
    Ok(Some(about.to_string()))
}

/// Validate an icon. `Ok(None)` clears it.
pub(crate) fn validate_icon(raw: &str) -> Result<Option<String>, String> {
    if raw.is_empty() {
        return Ok(None);
    }
    if PROFILE_ICONS.contains(&raw) {
        return Ok(Some(raw.to_string()));
    }
    Err(format!(
        "`icon` must be one of: {}",
        PROFILE_ICONS.join(", ")
    ))
}

/// Validate a value from one of the avatar's closed lists. `Ok(None)` clears it.
fn validate_choice(key: &str, allowed: &[&str], raw: &str) -> Result<Option<String>, String> {
    if raw.is_empty() {
        return Ok(None);
    }
    if allowed.contains(&raw) {
        return Ok(Some(raw.to_string()));
    }
    Err(format!("`{key}` must be one of: {}", allowed.join(", ")))
}

pub(crate) fn validate_avatar_color(raw: &str) -> Result<Option<String>, String> {
    validate_choice("avatar_color", AVATAR_COLORS, raw)
}

pub(crate) fn validate_avatar_shape(raw: &str) -> Result<Option<String>, String> {
    validate_choice("avatar_shape", AVATAR_SHAPES, raw)
}

/// A card field's check: `Ok(None)` clears it, `Err` says why it is refused.
type FieldCheck = fn(&str) -> Result<Option<String>, String>;

/// The card fields `PUT /profile/card` sets, each with its check, in the
/// order its refusals name them.
const EDITABLE: &[(&str, FieldCheck)] = &[
    ("full_name", validate_full_name),
    ("about", validate_about),
    ("icon", validate_icon),
    ("avatar_color", validate_avatar_color),
    ("avatar_shape", validate_avatar_shape),
];

/// The names `PUT /profile/card` sets, in order.
pub(crate) fn editable_fields() -> Vec<&'static str> {
    EDITABLE.iter().map(|(name, _)| *name).collect()
}

/// `a, b, c and d`.
fn spoken_list(names: &[&str]) -> String {
    match names.split_last() {
        Some((last, [])) => last.to_string(),
        Some((last, rest)) => format!("{} and {last}", rest.join(", ")),
        None => String::new(),
    }
}

/// A field of the body: absent leaves it, `null` or `""` clears it.
fn field<'a>(
    fields: &'a serde_json::Map<String, serde_json::Value>,
    key: &str,
) -> Result<Option<&'a str>, String> {
    match fields.get(key) {
        None => Ok(None),
        Some(serde_json::Value::Null) => Ok(Some("")),
        Some(serde_json::Value::String(text)) => Ok(Some(text.as_str())),
        Some(_) => Err(format!("`{key}` must be a string or null")),
    }
}

/// Why someone's card was not written: `card_hand` refused the caller
/// (`writers.rs`), or the write itself failed (`ProfileCardError`).
#[derive(Debug, PartialEq, Eq)]
pub enum CardWriteError {
    Refused(CardRefusal),
    Card(ProfileCardError),
}

impl From<ProfileCardError> for CardWriteError {
    fn from(error: ProfileCardError) -> Self {
        Self::Card(error)
    }
}

/// A card body that passed every check: each editable field with its
/// value (`None`: left as it is; `Some(None)`: cleared).
struct CheckedPatch(Vec<(&'static str, Option<Option<String>>)>);

/// The fields a write changed, as a notice says them: `full name and icon`.
fn spoken_fields(changed: &[&'static str]) -> String {
    let spoken: Vec<&str> = changed
        .iter()
        .map(|name| match *name {
            "full_name" => "full name",
            "about" => "About",
            "avatar_color" => "avatar colour",
            "avatar_shape" => "avatar shape",
            other => other,
        })
        .collect();
    spoken_list(&spoken)
}

impl CheckedPatch {
    fn as_patch(&self) -> Result<CardPatch<'_>, ProfileCardError> {
        let mut patch = CardPatch::default();
        for (name, value) in &self.0 {
            // `EDITABLE` names card fields only (a test holds it to
            // `ProfileCard::FIELDS`); a name that is none is refused, never
            // a value checked and dropped.
            let slot = patch.field_mut(name).ok_or_else(|| {
                tracing::error!(name, "an editable card field is no field of the card");
                ProfileCardError::Storage
            })?;
            *slot = value.as_ref().map(Option::as_deref);
        }
        Ok(patch)
    }
}

/// Check a card body whoever writes it: an unknown field or a refused value
/// rejects the whole body.
fn checked_patch(patch: &serde_json::Value) -> Result<CheckedPatch, ProfileCardError> {
    let Some(fields) = patch.as_object() else {
        return Err(ProfileCardError::Invalid(
            "the body must be a JSON object".into(),
        ));
    };
    if let Some(key) = fields
        .keys()
        .find(|k| !EDITABLE.iter().any(|(name, _)| name == k))
    {
        return Err(ProfileCardError::Invalid(format!(
            "unknown field `{key}`: only {} are set here",
            spoken_list(&editable_fields())
        )));
    }
    let mut checked = Vec::with_capacity(EDITABLE.len());
    for (name, validate) in EDITABLE {
        let value = field(fields, name)
            .map_err(ProfileCardError::Invalid)?
            .map(validate)
            .transpose()
            .map_err(ProfileCardError::Invalid)?;
        checked.push((*name, value));
    }
    Ok(CheckedPatch(checked))
}

impl Hub {
    /// The principal's card (empty when none is set).
    pub fn profile_card(&self, principal_id: &str) -> ProfileCard {
        self.store.profile_card(principal_id)
    }

    /// Every active person's card, by principal id: what the roster reads.
    pub fn profile_cards(&self) -> HashMap<String, ProfileCard> {
        self.store.profile_cards_by_principal()
    }

    /// Every active person's principal id and card by the `@name` they wear
    /// now, for the Building lists that name people (`Store::people_by_name`).
    pub fn people_by_name(&self) -> HashMap<String, (String, ProfileCard)> {
        self.store.people_by_name()
    }

    /// The caller sets its own full name and icon. The body names no person:
    /// the principal is the authenticated caller's. Any unknown field or
    /// refused value rejects the whole body and changes nothing. Every loca
    /// the person sits in is sent its roster again, which is how open
    /// clients learn the new label.
    pub fn update_profile_card(
        &self,
        principal_id: &str,
        patch: &serde_json::Value,
    ) -> Result<ProfileCard, ProfileCardError> {
        let patch = checked_patch(patch)?;
        let card = self
            .store
            .set_profile_card(principal_id, &patch.as_patch()?)?;
        self.announce_profile_card(principal_id);
        Ok(card)
    }

    /// `actor` sets `target`'s card, with the same checks as one's own
    /// (`writers::card_hand` says who may); someone else's write tells the
    /// person in a Building notification.
    pub fn update_profile_card_of(
        &self,
        actor: &RequestAuthority,
        target: &str,
        patch: &serde_json::Value,
    ) -> Result<ProfileCard, CardWriteError> {
        let (person, hand) = self
            .card_hand(actor, target, CardDeed::Write)
            .map_err(CardWriteError::Refused)?;
        let checked = checked_patch(patch)?;
        let patch = checked.as_patch()?;
        let telling = Telling {
            thing: "card",
            was: "changed",
            said: |whose, changed| {
                format!(
                    "changed {} card ({}). {} later change replaces it.",
                    whose.of(),
                    spoken_fields(changed),
                    whose.own()
                )
            },
        };
        Ok(self.write_card_of(actor, &person, hand, telling, |notice| {
            self.store.write_profile_card(&person.id, &patch, notice)
        })?)
    }

    /// Send the roster again in every loca where this principal holds a
    /// verified seat: the frame every client already takes on each join and
    /// leave, now carrying the new card.
    fn announce_profile_card(&self, principal_id: &str) {
        let cards = self.profile_cards();
        let rooms = self.rooms.lock_or_recover();
        let view = self.roster_view(cards);
        for room in rooms.values() {
            let seated = room.seat_principals.iter().any(|(identity, principal)| {
                principal == principal_id && room.members.contains_key(identity)
            });
            if seated {
                let members: Vec<Member> = room.member_list(&view);
                let _ = room.tx.send(ServerFrame::Members { members });
            }
        }
    }
}
