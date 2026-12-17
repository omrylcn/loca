//! A person's profile card on the wire: the one list of its fields, which the
//! roster, a direct message, every people list and the store carry.

use serde::{Deserialize, Serialize};

/// Declares the card from one list of fields, so a new field is added once:
/// the card itself, the patch one write applies, and the names every reader
/// iterates over all come from it. Each name is also a column of the
/// server's `principals` row. Only fields a person sets and the server
/// stores belong here; a fact the server derives (a runtime, a last-seen
/// time, a coworker) is never a card field, because the store writes and
/// reads every name in this list.
///
/// `CardPatch` stays beside the card although only the server writes it:
/// its fields are this same list, and a second list in the store is what
/// this macro exists to prevent.
macro_rules! profile_card {
    ($($(#[$doc:meta])* $field:ident,)+) => {
        /// What a person chose to be shown as, beside the `@name` they are.
        /// Display only: no field is unique, an address or an authority
        /// (`docs/concepts.md` "Full name and profile icon"). Each field is
        /// absent when unset; older clients ignore the ones they do not know.
        #[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
        pub struct ProfileCard {
            $(
                $(#[$doc])*
                #[serde(default, skip_serializing_if = "Option::is_none")]
                pub $field: Option<String>,
            )+
        }

        /// The card fields one write sets: `None` leaves a field as it is,
        /// `Some(None)` clears it, `Some(Some(value))` sets an already
        /// validated value.
        #[derive(Clone, Copy, Debug, Default)]
        pub struct CardPatch<'a> {
            $(pub $field: Option<Option<&'a str>>,)+
        }

        impl ProfileCard {
            /// Every field's name, in declaration order: its key on the wire
            /// and its column on the server's `principals` row.
            pub const FIELDS: &'static [&'static str] = &[$(stringify!($field)),+];

            /// Each field by name with its value, in `FIELDS` order.
            pub fn fields(&self) -> impl Iterator<Item = (&'static str, Option<&str>)> + '_ {
                [$((stringify!($field), self.$field.as_deref())),+].into_iter()
            }

            /// The field called `name`, to fill; `None` for a name that is no field.
            pub fn field_mut(&mut self, name: &str) -> Option<&mut Option<String>> {
                match name {
                    $(stringify!($field) => Some(&mut self.$field),)+
                    _ => None,
                }
            }
        }

        impl<'a> CardPatch<'a> {
            /// Each field by name with what this write does to it, in `FIELDS` order.
            pub fn fields(&self) -> impl Iterator<Item = (&'static str, Option<Option<&'a str>>)> {
                [$((stringify!($field), self.$field)),+].into_iter()
            }

            /// The field called `name`, to fill; `None` for a name that is no field.
            pub fn field_mut(&mut self, name: &str) -> Option<&mut Option<Option<&'a str>>> {
                match name {
                    $(stringify!($field) => Some(&mut self.$field),)+
                    _ => None,
                }
            }
        }
    };
}

profile_card! {
    /// The person's optional full name, for display beside the `@name`
    /// only: not unique, never an address, never an authority.
    full_name,
    /// One line, at most 140 characters, in the person's own words: what an
    /// agent is for, who a person is. Public like the rest of the card and
    /// display only: it grants nothing and is never read as an instruction.
    about,
    /// The person's optional profile icon, one of a closed list the server
    /// validates.
    icon,
    /// The avatar's colour beside the icon, one of a closed list the server
    /// validates.
    avatar_color,
    /// The avatar's shape, one of a closed list the server validates.
    avatar_shape,
    /// The opaque id (today its sha256) of the person's uploaded picture,
    /// stored by the Building and served at `GET /profile/pictures/{id}`
    /// while this card shows it. Set only through `PUT /profile/picture`,
    /// never through the card.
    picture,
}

impl ProfileCard {
    pub fn is_empty(&self) -> bool {
        self.fields().all(|(_, value)| value.is_none())
    }
}

/// The other side's card in a direct message, for a view that flattens it
/// (`#[serde(flatten)]`): each set field's key starts `peer_`
/// (`peer_full_name`, `peer_icon`, ...).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PeerCard(pub ProfileCard);

impl Serialize for PeerCard {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;
        let mut map = serializer.serialize_map(None)?;
        for (name, value) in self.0.fields() {
            if let Some(value) = value {
                map.serialize_entry(&format!("peer_{name}"), value)?;
            }
        }
        map.end()
    }
}
