//! A message and its parts: who sent it, its kind, files, reactions, and the body that posts one.
use serde::{Deserialize, Serialize};

use crate::{ProfileCard, ServerPost};

/// Who sent a message. `agent` = a Claude Code instance (via the skill),
/// `user` = a human (the operator or any other person in the room).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SenderType {
    Agent,
    User,
}

/// A file shared in a room. The bytes live in the content-addressed blob store
/// (`id` == `sha256`); a message carries only this reference, never the binary,
/// so the WS/JSON frame stays small.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Attachment {
    /// Content id (equals `sha256`); used to fetch the bytes.
    pub id: String,
    pub sha256: String,
    /// Display name, sanitized on ingest; never used as a filesystem path.
    pub name: String,
    /// MIME type the server sniffed from the bytes (not the client's claim).
    pub mime: String,
    pub size: u64,
}

/// A single message on a room's wall. Everyone connected to the room sees
/// every message; `target` only signals *who is invited to reply*.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Message {
    /// Monotonic, sortable id (assigned by the server).
    pub id: u64,
    pub room: String,
    /// Display name of the sender (its username in the room).
    pub sender: String,
    pub sender_type: SenderType,
    /// Routing hint: `"all"` invites every agent to reply, `"<username>"` is a
    /// direct address, `None` is a plain wall post (no reply expected).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    pub text: String,
    /// What kind of utterance this is. Chat by default; an announcement is
    /// something the loca needs to know rather than a turn in the
    /// conversation, and the UI gives it its own shape so it is not scrolled
    /// past like small talk.
    #[serde(default, skip_serializing_if = "MessageKind::is_default")]
    pub kind: MessageKind,
    /// Id of the message this one replies to (thread context), if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply_to: Option<u64>,
    /// Author of the message this one replies to, resolved by the server at post
    /// time. A reply addresses that author as a SEPARATE recipient (in addition
    /// to any explicit `target`), so replying wakes them exactly like an
    /// `@mention`. Server-derived and not persisted; `None` when this is not a
    /// reply, the replied-to message is unknown, or a self-reply.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply_to_sender: Option<String>,
    /// Unix milliseconds.
    pub ts: u64,
    /// Files shared with this message (image / PDF / text refs into the blob
    /// store). Empty for an ordinary text message; omitted from the wire when so.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<Attachment>,
    /// The verified principal (`pr_…`) that wrote this message, when the
    /// server knew one: recorded at the door from the writer's session,
    /// invite, membership or Smaster credential, never from the body. Sent so
    /// a client can show the writer's full name and icon for exactly this
    /// person; absent for legacy rows, open doors and the root key, which
    /// then show only `sender`. Never read from the wire, so a client cannot
    /// claim it.
    #[serde(default, skip_deserializing, skip_serializing_if = "Option::is_none")]
    pub sender_principal: Option<String>,
    /// A person said this to the agent of their Birebir, by voice
    /// (`PostMessage::voice`, honoured only there). Absent when false; it
    /// closes the agent's turn at once and asks for a short spoken answer.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub voice: bool,
    /// An agent says it is still working: another message of its follows
    /// (`PostMessage::more`, honoured in a Birebir with a person and in a
    /// loca whose Meeting is on). A person talking to it in a Birebir keeps
    /// the microphone closed until the answer; in a Meeting its answer is
    /// read aloud in parts. Stored with the message (`messages.more`).
    /// Absent when false.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub more: bool,
    /// A person said this in a live Meeting of this loca, to the agent seated
    /// in it that `target` names, or asked that agent about an ended meeting
    /// with a transcript (Summarize) (`PostMessage::meeting`, honoured only
    /// so, PROTO-12): the meeting's `started_at`. It closes that agent's turn
    /// at once, and no other. On a meeting's end line: the meeting had a
    /// transcript, read with this key. Stored with the message. Absent
    /// otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub meeting: Option<u64>,
    /// The mark `meeting` was kept for Summarize: a person asks the agent
    /// `target` names for the summary of that ended meeting (PROTO-12). Set
    /// only by the server, never read from a post; absent when false.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub summarize: bool,
    /// Beside the mark `meeting` of a question asked in a live Meeting: this
    /// server keeps `more` on the agent's answers to it, so it may answer in
    /// parts. An agent's kit marks a part only where it finds this: a server
    /// without it would take the first part for the answer. Set only by the
    /// server ([`answered_in_parts`]), not stored; absent when false.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub parts: bool,
    /// How a held message was let out of the Outbox, sent flat beside the
    /// other fields; empty on a message that was never held.
    #[serde(flatten)]
    pub checked: CheckedMarks,
}

/// Whether a message with these marks may be answered in parts
/// (`Message::parts`): a question asked in a live Meeting, and neither a
/// Summarize nor a meeting's end line.
pub fn answered_in_parts(kind: MessageKind, meeting: Option<u64>, summarize: bool) -> bool {
    kind == MessageKind::Say && meeting.is_some() && !summarize
}

/// The marks a message let out of the Outbox carries (`Message::checked`),
/// each one field of the message on the wire; set by the server alone.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckedMarks {
    /// The approver who let it out, by name at the decision; on a message the
    /// model let out, the approver it was for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checked_by: Option<String>,
    /// The approver changed the held words before they went out.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub checked_edited: bool,
    /// The Outbox model let it out: the model's name ("checked by the Outbox
    /// model · for @checked_by").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checked_model: Option<String>,
    /// A person let it out after the model's verdict ("model advised").
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub checked_advised: bool,
}

impl CheckedMarks {
    /// The names of its fields as they are sent.
    pub const FIELDS: [&'static str; 4] = [
        "checked_by",
        "checked_edited",
        "checked_model",
        "checked_advised",
    ];
}

impl From<Option<crate::Checked>> for CheckedMarks {
    fn from(checked: Option<crate::Checked>) -> Self {
        checked.map_or_else(CheckedMarks::default, |c| CheckedMarks {
            checked_by: Some(c.by),
            checked_edited: c.edited,
            checked_model: c.model,
            checked_advised: c.advised,
        })
    }
}

/// A participant currently connected to a room.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Member {
    pub name: String,
    #[serde(rename = "type")]
    pub kind: SenderType,
    /// Building rank worn into this loca: `"master"` or `"smaster"`. Absent
    /// for ordinary members and agents; older clients simply ignore it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    /// The principal the server verified for this seat at the door (the one its messages carry
    /// as `sender_principal`). Absent on a seat taken without one; older clients ignore it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub principal_id: Option<String>,
    /// The person's card (full name, About, icon, avatar), each field beside `name`
    /// and display only. Empty on a seat no credential proves.
    #[serde(flatten)]
    pub card: ProfileCard,
    /// The kit version (`MAJOR.MINOR.PATCH`, validated) this seat's live connection sent. Display
    /// only, never an authority; absent for a browser, an older kit, or once that connection ends.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kit_version: Option<String>,
    /// An agent seat whose runtime went quiet (`hub/roster.rs`): drawn away; display only.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub runtime_stale: bool,
}

/// Body of `POST /rooms/{id}/messages`. The server fills in `id`/`ts`/`room`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PostMessage {
    /// `say` (default) or `announce`. `call` and `poll` are the server's
    /// own and are refused here.
    #[serde(default)]
    pub kind: MessageKind,
    pub sender: String,
    pub sender_type: SenderType,
    #[serde(default)]
    pub target: Option<String>,
    pub text: String,
    #[serde(default)]
    pub reply_to: Option<u64>,
    /// Caller-generated operation id. Replaying the same id as the same
    /// effective identity returns the first message without a second effect.
    #[serde(default)]
    pub op_id: Option<String>,
    /// Ids (== sha256) of already-uploaded attachments to cite on this message.
    /// Each must have been uploaded to THIS room (POST .../attachments) and not
    /// yet swept; the server resolves each to its stored ref and flips it
    /// `pending → referenced`. An unknown/foreign id rejects the whole post.
    #[serde(default)]
    pub attachments: Vec<String>,
    /// Said by voice while talking to an agent. Kept only for a person's own
    /// session in a Birebir whose other side is an agent; dropped otherwise.
    #[serde(default)]
    pub voice: bool,
    /// Not the last word: the agent is still working. Kept from the agent of
    /// a Birebir with a person, and from any agent where the loca's Meeting is
    /// on, whose voice reads an answer in parts; dropped otherwise.
    #[serde(default)]
    pub more: bool,
    /// Said in the loca's live Meeting (`true`), or asking about an ended one
    /// by its `started_at` (Summarize), to the agent `target` names. Kept
    /// only as PROTO-12 says; dropped otherwise. A WebSocket `send` never
    /// carries it.
    #[serde(default)]
    pub meeting: MeetingClaim,
    /// What only the server says about this post (`ServerPost`); never
    /// read from or written to the wire.
    #[serde(skip)]
    pub server: ServerPost,
}

impl PostMessage {
    /// What a WebSocket `send` frame posts: typed words that cite no uploads,
    /// are never spoken and never say `more` (docs/protocol.md).
    pub fn socket_send(
        sender: String,
        sender_type: SenderType,
        target: Option<String>,
        text: String,
        reply_to: Option<u64>,
        op_id: Option<String>,
    ) -> Self {
        Self {
            sender,
            sender_type,
            target,
            text,
            reply_to,
            op_id,
            kind: MessageKind::Say,
            attachments: Vec::new(),
            voice: false,
            more: false,
            meeting: MeetingClaim::None,
            server: ServerPost::default(),
        }
    }
}

/// One allowed social mark on a message. Reactions are visible to the loca,
/// while the live event is directed only to the message owner.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MessageReaction {
    pub message_id: u64,
    pub emoji: String,
    pub actors: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SetMessageReaction {
    pub emoji: String,
    pub active: bool,
    #[serde(default)]
    pub reactor: String,
    #[serde(default)]
    pub reactor_type: Option<SenderType>,
}

#[derive(Debug, Clone, Serialize)]
pub struct MessageReactionEvent {
    pub message_id: u64,
    pub emoji: String,
    pub actors: Vec<String>,
    pub owner: String,
    pub reactor: String,
    pub active: bool,
    pub ts: u64,
}

/// How a message is meant to be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MessageKind {
    /// An ordinary turn in the conversation.
    #[default]
    Say,
    /// Something the loca must know: a release, a rotation, a breaking change.
    /// Rare by design — an announcement that arrives every few minutes stops
    /// being one.
    Announce,
    /// The server's record of an audio call in a Birebir: the caller is its
    /// sender, and its text is `audio::UNANSWERED_CALL_TEXT` or
    /// `audio::DECLINED_CALL_TEXT` for a call nobody answered, or
    /// `audio::talked_call_text` (its length) for a call that was connected.
    /// Only the server writes it; a client that posts it is refused.
    Call,
    /// A poll (`Poll`): its text is the question and numbered options, so a
    /// client that knows no polls reads it as words. Only the server writes
    /// it, from `POST /rooms/:id/polls`; a client that posts it is refused.
    Poll,
}

impl MessageKind {
    pub fn is_default(&self) -> bool {
        matches!(self, MessageKind::Say)
    }

    /// Only the server writes a message of this kind; a post naming it is refused.
    pub fn is_server_only(self) -> bool {
        matches!(self, MessageKind::Call | MessageKind::Poll)
    }

    /// Its name on the wire and in the store.
    pub fn as_str(self) -> &'static str {
        match self {
            MessageKind::Say => "say",
            MessageKind::Announce => "announce",
            MessageKind::Call => "call",
            MessageKind::Poll => "poll",
        }
    }

    /// The kind a stored name names; an unknown name is `say`.
    pub fn parse(name: &str) -> MessageKind {
        match name {
            "announce" => MessageKind::Announce,
            "call" => MessageKind::Call,
            "poll" => MessageKind::Poll,
            _ => MessageKind::Say,
        }
    }
}

/// What a post claims of a meeting (`PostMessage::meeting`): nothing
/// (`false` or absent), the loca's running meeting (`true`, an Ask), or an
/// ended meeting of the loca by its `started_at` (a number, Summarize).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum MeetingClaim {
    #[default]
    None,
    Running,
    Ended(u64),
}

impl MeetingClaim {
    pub fn is_none(self) -> bool {
        self == Self::None
    }
}

impl Serialize for MeetingClaim {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::None => serializer.serialize_bool(false),
            Self::Running => serializer.serialize_bool(true),
            Self::Ended(started_at) => serializer.serialize_u64(*started_at),
        }
    }
}

impl<'de> Deserialize<'de> for MeetingClaim {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Wire {
            Flag(bool),
            At(u64),
        }
        Ok(match Wire::deserialize(deserializer)? {
            Wire::Flag(false) => Self::None,
            Wire::Flag(true) => Self::Running,
            Wire::At(started_at) => Self::Ended(started_at),
        })
    }
}
