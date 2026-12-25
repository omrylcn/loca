//! Building notifications: who may send to whom, the send limit, a recipient's
//! list and read marks (docs/concepts.md "Notifications"). Not a chat message,
//! not a loca message.
//!
//! Who sends: the Master, to everyone, any group, the ranks or every agent;
//! a Smaster, to groups it founded or belongs to and to the ranks (the
//! Master and every Smaster); the configured caretaker (`loca-care`), only
//! to every agent and only about Loca itself, with a copy to the Master so
//! the Master sees what it said. Other members and agents never send.
//!
//! A recipient's own client fetching a notification records that it reached
//! them (`delivered_at`). That is not a read: for an agent a notification is
//! context, and reading is a person's mark (PRINCIPLES, "Building
//! notifications"). The sender, and the Master for every notification, sees
//! who it reached.
//!
//! The audience is resolved at send time and frozen as one receipt per
//! recipient. Agents among the recipients also get a `notification` frame on
//! their Lobby line; browsers pick new ones up with the health poll.
//!
//! Lock discipline: nothing here holds a hub lock across another. Group
//! membership is read through `groups_for` (which clones out of the leaf
//! `groups` lock), and the store connection is taken once per call.

use std::collections::{BTreeSet, HashSet};
use std::sync::Arc;

use protocol::SenderType;

use super::{BuildingRole, Hub, LobbyEvent, RequestAuthority};
use crate::store::notifications::MasterNotice;
use crate::store::{
    NotificationPage, NotificationRecipientRow, NotificationRow, NotificationSend, SendLimit,
    SentNotificationRow,
};

pub const NOTIFICATION_TITLE_MAX: usize = 120;
pub const NOTIFICATION_BODY_MAX: usize = 2000;

/// The sending limit: at most this many notifications from one sender in any
/// [`NOTIFICATION_SEND_WINDOW_MS`]; the next is refused (429) until the
/// oldest of them leaves the window.
///
/// Every notification writes one row per recipient and lands in everyone's
/// list, so a runaway or hostile client could otherwise flood the whole
/// Building without bound. Six in ten minutes is more than anyone announcing
/// things by hand needs, and few enough that a person would call more a
/// flood. It applies to the Master too: it guards against a runaway client,
/// not against authority. It is counted from the stored notifications, in the
/// transaction that would store the next one, so a restart does not reset it
/// and two sends at once cannot both take the last place.
///
/// `NOTIFICATION_RATE_LIMIT` changes the count at start-up (a shared test
/// server sends more than six); the window stays fixed.
pub const NOTIFICATION_SEND_LIMIT: u32 = 6;
/// The window [`NOTIFICATION_SEND_LIMIT`] counts over: ten minutes.
pub const NOTIFICATION_SEND_WINDOW_MS: u64 = 10 * 60 * 1000;
const PAGE_DEFAULT: u32 = 50;
const PAGE_MAX: u32 = 100;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotificationError {
    /// No signed-in person behind the request.
    Unauthenticated,
    /// The caretaker notifies every agent, and nobody else.
    CaretakerAgentsOnly,
    /// Members and agents never send.
    RankRequired,
    /// A Smaster with no group has nobody to notify.
    NoGroup,
    /// Only the Master notifies everyone.
    MasterOnly,
    /// No such group — or one this sender may not see; the answer is the same.
    NoSuchGroup,
    /// An archived group takes no notification.
    ArchivedGroup,
    /// Nobody chosen.
    NoAudience,
    /// The chosen audience holds nobody but the sender.
    NoRecipients,
    /// Title or body out of bounds.
    InvalidTitle,
    InvalidBody,
    /// No such notification among the caller's own.
    NotFound,
    /// A memory-only server keeps no notifications.
    Unavailable,
    Storage,
    /// The sender already sent `max` in the window; the next fits in
    /// `retry_after_secs` (rounded up, at least 1).
    RateLimited {
        max: u32,
        retry_after_secs: u64,
    },
}

impl NotificationError {
    pub fn message(self) -> &'static str {
        match self {
            Self::Unauthenticated => "sign in first",
            Self::CaretakerAgentsOnly => {
                "the caretaker notifies every agent, and nobody else: send with {\"agents\": true}"
            }
            Self::RankRequired => "only the Master, a Smaster or the caretaker sends notifications",
            Self::NoGroup => "you belong to no group, so there is nobody to notify",
            Self::MasterOnly => "only the Master notifies everyone or every agent",
            Self::NoSuchGroup => "no such group",
            Self::ArchivedGroup => "this group is archived",
            Self::NoAudience => "choose who receives it: everyone or one or more groups",
            Self::NoRecipients => "nobody but you is in that audience yet",
            Self::InvalidTitle => "a title is 1-120 characters of plain text on one line",
            Self::InvalidBody => "a body is at most 2000 characters of plain text",
            Self::NotFound => "no such notification",
            Self::Unavailable => "notifications need a persistent database (DB_PATH)",
            Self::Storage => "could not save — try again",
            Self::RateLimited { .. } => {
                "too many notifications sent recently — wait, then try again"
            }
        }
    }
}

/// Who a notification is for, as the sender asks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotificationAudience {
    All,
    Groups(Vec<String>),
    /// The Master and every Smaster.
    Ranks,
    /// Every agent of the Building.
    Agents,
}

/// One notification as its recipient reads it.
#[derive(Debug, Clone, serde::Serialize)]
pub struct NotificationView {
    pub id: i64,
    pub title: String,
    pub body: String,
    /// The sender's name when it was sent.
    pub from: String,
    /// `{"all": true}` or `{"groups": [names]}` — only groups the reader
    /// itself can see are named.
    pub audience: serde_json::Value,
    pub created_at: u64,
    pub read: bool,
    /// What the notice's button does in the page, for a notice an account
    /// check sent (`profile-email`: open Profile at the e-mail), a
    /// coworker request (`coworker-request`: Accept and Decline), an
    /// agent's first message waiting for its approver (`outbox`: open the
    /// Outbox), the Outbox model's pause (`outbox-model`: read Building ›
    /// Settings › Outbox again), or an agent come into locas to choose
    /// (`outbox-locas`: open its Locas).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub action: Option<&'static str>,
    /// The coworker request the notice asks about, as it stands now
    /// (`Hub::coworker_notice`): `{id, agent, state}`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub coworker_request: Option<serde_json::Value>,
    /// The agent a to-choose notice is about: `{"agent": {"id", "name"}}`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub outbox_locas: Option<serde_json::Value>,
}

/// One notification as its sender reviews it: how many received and read
/// it, never who. `recipients` is everyone it went to and is `people +
/// agents`; `read` counts people only, so it is read against `people`.
#[derive(Debug, Clone, serde::Serialize)]
pub struct SentNotificationView {
    pub id: i64,
    /// Who sent it: the Master sees every notification, not only its own.
    pub from: String,
    /// How many recipients' own clients fetched it.
    pub delivered: u64,
    pub title: String,
    pub body: String,
    pub audience: serde_json::Value,
    pub created_at: u64,
    pub recipients: u64,
    pub people: u64,
    pub agents: u64,
    pub read: u64,
}

impl SentNotificationView {
    fn from_row(row: SentNotificationRow) -> Self {
        Self {
            id: row.id,
            from: row.sender_name,
            delivered: row.delivered,
            title: row.title,
            body: row.body,
            audience: parse_audience(&row.audience),
            created_at: row.created_at,
            recipients: row.recipients,
            people: row.recipients.saturating_sub(row.agents),
            agents: row.agents,
            read: row.read,
        }
    }
}

/// A group a sender may address.
#[derive(Debug, Clone, serde::Serialize)]
pub struct AudienceGroup {
    pub id: String,
    pub name: String,
    pub members: usize,
}

/// What the composer offers this viewer.
#[derive(Debug, Clone, serde::Serialize)]
pub struct AudienceOptions {
    pub can_send: bool,
    pub everyone: bool,
    pub groups: Vec<AudienceGroup>,
    /// May send to the Master and every Smaster.
    pub ranks: bool,
    /// May send to every agent.
    pub agents: bool,
}

fn valid_title(title: &str) -> Option<String> {
    let title = title.trim();
    (!title.is_empty()
        && title.chars().count() <= NOTIFICATION_TITLE_MAX
        && !title.chars().any(char::is_control))
    .then(|| title.to_string())
}

fn valid_body(body: &str) -> Option<String> {
    let body = body.replace("\r\n", "\n");
    let body = body.trim();
    (body.chars().count() <= NOTIFICATION_BODY_MAX
        && !body
            .chars()
            .any(|c| c.is_control() && c != '\n' && c != '\t'))
    .then(|| body.to_string())
}

/// May this viewer send at all, and as whom? `caretaker` says the viewer
/// is the configured caretaker, verified by its principal.
fn sender_of(
    viewer: &RequestAuthority,
    caretaker: bool,
) -> Result<(String, String), NotificationError> {
    if caretaker {
        let id = viewer
            .principal_id
            .clone()
            .ok_or(NotificationError::RankRequired)?;
        let name = viewer
            .display_name
            .clone()
            .unwrap_or_else(|| "loca-care".into());
        return Ok((id, name));
    }
    if viewer.kind == Some(SenderType::Agent) {
        return Err(NotificationError::RankRequired);
    }
    match viewer.building_role {
        Some(BuildingRole::Master) => Ok((
            viewer
                .principal_id
                .clone()
                .unwrap_or_else(|| "master".into()),
            viewer
                .display_name
                .clone()
                .unwrap_or_else(|| "Master".into()),
        )),
        Some(BuildingRole::Smaster) => {
            let id = viewer
                .principal_id
                .clone()
                .ok_or(NotificationError::RankRequired)?;
            let name = viewer
                .display_name
                .clone()
                .unwrap_or_else(|| "Smaster".into());
            Ok((id, name))
        }
        _ => Err(NotificationError::RankRequired),
    }
}

fn parse_audience(text: &str) -> serde_json::Value {
    serde_json::from_str(text).unwrap_or_else(|_| serde_json::json!({}))
}

/// The live `notification` frame of a stored notification: the row as its
/// recipients read it, with the fields `docs/protocol-frames.json` lists. It
/// carries no credential and no group name.
fn notification_frame(row: &NotificationRow) -> serde_json::Value {
    let scope = if parse_audience(&row.audience).get("groups").is_some() {
        "group"
    } else {
        "building"
    };
    serde_json::json!({
        "t": "notification",
        "id": row.id,
        "title": row.title,
        "body": row.body,
        "from": row.sender_name,
        "scope": scope,
        "created_at": row.created_at,
    })
}

impl Hub {
    /// Is this viewer the caretaker, by the principal it proves
    /// (`caretakers.rs`)? A display name alone is a label.
    fn is_verified_caretaker(&self, viewer: &RequestAuthority) -> bool {
        viewer.kind == Some(SenderType::Agent) && self.caretaker_for_authority(viewer).is_some()
    }

    /// The groups this viewer may address: every live group for the Master,
    /// the ones a Smaster founded or belongs to. Archived groups are left out.
    fn addressable_groups(&self, viewer: &RequestAuthority) -> Vec<super::GroupView> {
        self.groups_for(viewer)
            .into_iter()
            .filter(|g| !g.archived)
            .collect()
    }

    /// `GET /notifications/audiences`: what the composer offers.
    pub fn notification_audiences(&self, viewer: &RequestAuthority) -> AudienceOptions {
        let caretaker = self.is_verified_caretaker(viewer);
        let persistent = self.store.is_persistent();
        if sender_of(viewer, caretaker).is_err() {
            return AudienceOptions {
                can_send: false,
                everyone: false,
                groups: Vec::new(),
                ranks: false,
                agents: false,
            };
        }
        if caretaker {
            return AudienceOptions {
                can_send: persistent,
                everyone: false,
                groups: Vec::new(),
                ranks: false,
                agents: true,
            };
        }
        let everyone = viewer.is_master();
        let me = viewer.principal_id.as_deref();
        let groups: Vec<AudienceGroup> = self
            .addressable_groups(viewer)
            .into_iter()
            .map(|g| AudienceGroup {
                // Who it would reach: the sender never notifies itself.
                members: g
                    .members
                    .iter()
                    .filter(|m| Some(m.principal_id.as_str()) != me)
                    .count(),
                id: g.id,
                name: g.name,
            })
            .collect();
        AudienceOptions {
            // Every rank may write to the ranks, so a rank can always send.
            can_send: persistent,
            everyone,
            groups,
            ranks: true,
            agents: everyone,
        }
    }

    /// Send one notification. The audience is resolved now and frozen.
    pub fn send_notification(
        &self,
        viewer: &RequestAuthority,
        title: &str,
        body: &str,
        audience: NotificationAudience,
    ) -> Result<SentNotificationView, NotificationError> {
        let caretaker = self.is_verified_caretaker(viewer);
        let (sender_id, sender_name) = sender_of(viewer, caretaker)?;
        if caretaker && !matches!(audience, NotificationAudience::Agents) {
            return Err(NotificationError::CaretakerAgentsOnly);
        }
        let title = valid_title(title).ok_or(NotificationError::InvalidTitle)?;
        let body = valid_body(body).ok_or(NotificationError::InvalidBody)?;
        if !self.store.is_persistent() {
            return Err(NotificationError::Unavailable);
        }
        let (recipients, stored_audience): (BTreeSet<String>, serde_json::Value) = match audience {
            NotificationAudience::All => {
                if !viewer.is_master() {
                    return Err(NotificationError::MasterOnly);
                }
                let everyone = self
                    .store
                    .active_principals()
                    .into_iter()
                    .map(|p| p.id)
                    .collect();
                (everyone, serde_json::json!({ "all": true }))
            }
            NotificationAudience::Groups(ids) => {
                let wanted: BTreeSet<String> = ids
                    .into_iter()
                    .map(|id| id.trim().to_string())
                    .filter(|id| !id.is_empty())
                    .collect();
                let mine = self.groups_for(viewer);
                if mine.is_empty() && !viewer.is_master() {
                    return Err(NotificationError::NoGroup);
                }
                if wanted.is_empty() {
                    return Err(NotificationError::NoAudience);
                }
                let mut people = BTreeSet::new();
                let mut named = Vec::new();
                for id in &wanted {
                    let group = mine
                        .iter()
                        .find(|g| &g.id == id)
                        .ok_or(NotificationError::NoSuchGroup)?;
                    if group.archived {
                        return Err(NotificationError::ArchivedGroup);
                    }
                    people.extend(group.members.iter().map(|m| m.principal_id.clone()));
                    named.push(serde_json::json!({ "id": group.id, "name": group.name }));
                }
                (people, serde_json::json!({ "groups": named }))
            }
            NotificationAudience::Ranks => {
                let ranks = self
                    .store
                    .active_principals()
                    .into_iter()
                    .filter(|p| matches!(p.role, BuildingRole::Master | BuildingRole::Smaster))
                    .map(|p| p.id)
                    .collect();
                (ranks, serde_json::json!({ "ranks": true }))
            }
            NotificationAudience::Agents => {
                if !viewer.is_master() && !caretaker {
                    return Err(NotificationError::MasterOnly);
                }
                let mut agents: BTreeSet<String> = self
                    .store
                    .active_principals()
                    .into_iter()
                    .filter(|p| p.kind == SenderType::Agent)
                    .map(|p| p.id)
                    .collect();
                // What the caretaker tells the agents, the Master sees too.
                if caretaker {
                    agents.extend(
                        self.store
                            .active_principals()
                            .into_iter()
                            .filter(|p| p.role == BuildingRole::Master)
                            .map(|p| p.id),
                    );
                }
                (agents, serde_json::json!({ "agents": true }))
            }
        };
        let recipients: Vec<String> = recipients.into_iter().filter(|p| p != &sender_id).collect();
        if recipients.is_empty() {
            return Err(NotificationError::NoRecipients);
        }
        let created_at = self.now();
        let max = self.notification_send_limit();
        let counted = self.notification_count_keys(viewer, &sender_id);
        let created = match self
            .store
            .create_notification(
                &sender_id,
                &sender_name,
                &stored_audience.to_string(),
                &title,
                &body,
                created_at,
                &recipients,
                SendLimit {
                    senders: &counted,
                    max,
                    window_ms: NOTIFICATION_SEND_WINDOW_MS,
                },
            )
            .map_err(|_| NotificationError::Storage)?
            .ok_or(NotificationError::Unavailable)?
        {
            NotificationSend::Created(created) => created,
            NotificationSend::Limited { retry_after_ms } => {
                return Err(NotificationError::RateLimited {
                    max,
                    retry_after_secs: retry_after_ms.div_ceil(1000).max(1),
                })
            }
        };
        self.announce_notification(&recipients, &created.notification);
        // Nothing after the commit can fail: the counts were taken in the
        // transaction that stored it.
        Ok(SentNotificationView {
            id: created.notification.id,
            from: sender_name,
            delivered: 0,
            title,
            body,
            audience: stored_audience,
            created_at,
            recipients: created.recipients,
            people: created.recipients.saturating_sub(created.agents),
            agents: created.agents,
            read: 0,
        })
    }

    /// Every `sender_principal` this sender's notifications may be stored
    /// under, for the sending limit. Anyone but the Master is its principal.
    /// A Master is stored as its principal when it has one and as `"master"`
    /// when it has none (no `ADMIN_TOKEN`, or a session without a profile),
    /// so a Master is counted over both: however it signs in, one count.
    /// What is stored, and whose Sent list shows it, does not change.
    fn notification_count_keys(&self, viewer: &RequestAuthority, sender_id: &str) -> Vec<String> {
        let mut keys = vec![sender_id.to_string()];
        if viewer.is_master() {
            let master = self.store.active_master_principal().map(|p| p.id);
            for key in ["master".to_string()].into_iter().chain(master) {
                if !keys.contains(&key) {
                    keys.push(key);
                }
            }
        }
        keys
    }

    /// A notice for the Master alone about one thing (`about`, its id), to be
    /// written in the transaction of what it tells; `None` without a Master.
    pub(super) fn master_notice(
        &self,
        about: &'static str,
        id: &str,
        title: String,
        body: String,
    ) -> Option<MasterNotice> {
        let master = self.store.active_master_principal()?;
        Some(MasterNotice {
            master: master.id,
            master_name: master.display_name,
            about: (about, id.to_string()),
            title,
            body,
        })
    }

    /// Say a notice that was written to the Master's own connections.
    pub(super) fn announce_to_master(
        &self,
        row: Option<NotificationRow>,
        notice: Option<&MasterNotice>,
    ) {
        if let (Some(row), Some(notice)) = (row, notice) {
            self.announce_notification(std::slice::from_ref(&notice.master), &row);
        }
    }

    /// Agents hear a stored notification on their Lobby line; browsers pick
    /// it up with the health poll. One frame (`notification_frame`) goes to
    /// every recipient's socket.
    pub(super) fn announce_notification(&self, recipients: &[String], row: &NotificationRow) {
        let _ = self.lobby_tx.send(LobbyEvent::Notification {
            recipients: Arc::new(recipients.iter().cloned().collect::<HashSet<_>>()),
            frame: Arc::new(notification_frame(row).to_string()),
        });
    }

    fn reader_of(viewer: &RequestAuthority) -> Result<String, NotificationError> {
        viewer
            .principal_id
            .clone()
            .ok_or(NotificationError::Unauthenticated)
    }

    /// The audience as this reader may see it: "everyone", or only the
    /// groups it can see itself (never another group's name).
    fn audience_for_reader(&self, stored: &str, visible: &HashSet<String>) -> serde_json::Value {
        let audience = parse_audience(stored);
        if audience.get("all").is_some() {
            return serde_json::json!({ "all": true });
        }
        for whole in ["agents", "ranks"] {
            if audience.get(whole).is_some() {
                return serde_json::json!({ whole: true });
            }
        }
        // A notice to one person (a new key from the Master): its reader is
        // that person.
        if audience.get("person").is_some() {
            return serde_json::json!({ "person": true });
        }
        let names: Vec<serde_json::Value> = audience
            .get("groups")
            .and_then(|g| g.as_array())
            .map(|groups| {
                groups
                    .iter()
                    .filter(|g| {
                        g.get("id")
                            .and_then(|id| id.as_str())
                            .is_some_and(|id| visible.contains(id))
                    })
                    .filter_map(|g| g.get("name").cloned())
                    .collect()
            })
            .unwrap_or_default();
        serde_json::json!({ "groups": names })
    }

    /// `GET /notifications`: the caller's own, newest first, and its unread
    /// count.
    pub fn notifications_of(
        &self,
        viewer: &RequestAuthority,
        since: Option<i64>,
        before: Option<i64>,
        limit: Option<u32>,
        oldest_first: bool,
    ) -> Result<(Vec<NotificationView>, u64, bool), NotificationError> {
        let me = Self::reader_of(viewer)?;
        let limit = limit.unwrap_or(PAGE_DEFAULT).clamp(1, PAGE_MAX);
        let (rows, unread) = self
            .store
            .notifications_for(
                &me,
                NotificationPage {
                    since,
                    before,
                    // One extra row says whether an older page exists.
                    limit: limit + 1,
                    oldest_first,
                },
            )
            .map_err(|_| NotificationError::Storage)?;
        let more = rows.len() > limit as usize;
        // This recipient's own client fetched them: they reached it.
        let fetched: Vec<i64> = rows.iter().take(limit as usize).map(|row| row.id).collect();
        if let Err(error) = self
            .store
            .mark_notifications_delivered(&me, &fetched, self.now())
        {
            tracing::warn!(%error, "could not record notification delivery");
        }
        let visible: HashSet<String> = self.groups_for(viewer).into_iter().map(|g| g.id).collect();
        let list = rows
            .into_iter()
            .take(limit as usize)
            .map(|row: NotificationRow| {
                let coworker_request = self.coworker_notice(&row.audience);
                let action = crate::store::account_check_action(&row.audience)
                    .or(coworker_request.as_ref().map(|_| "coworker-request"))
                    .or(crate::store::outbox::outbox_action(&row.audience));
                NotificationView {
                    outbox_locas: self.outbox_locas_notice(&row.audience),
                    coworker_request,
                    action,
                    audience: self.audience_for_reader(&row.audience, &visible),
                    id: row.id,
                    title: row.title,
                    body: row.body,
                    from: row.sender_name,
                    created_at: row.created_at,
                    read: row.read_at.is_some(),
                }
            })
            .collect();
        Ok((list, unread, more))
    }

    pub fn read_notification(
        &self,
        viewer: &RequestAuthority,
        id: i64,
    ) -> Result<(), NotificationError> {
        let me = Self::reader_of(viewer)?;
        match self.store.mark_notification_read(id, &me, self.now()) {
            Ok(true) => Ok(()),
            Ok(false) => Err(NotificationError::NotFound),
            Err(_) => Err(NotificationError::Storage),
        }
    }

    pub fn read_all_notifications(
        &self,
        viewer: &RequestAuthority,
    ) -> Result<u64, NotificationError> {
        let me = Self::reader_of(viewer)?;
        self.store
            .mark_all_notifications_read(&me, self.now())
            .map_err(|_| NotificationError::Storage)
    }

    /// `GET /notifications/sent`: what this sender sent, with counts.
    pub fn sent_notifications(
        &self,
        viewer: &RequestAuthority,
        before: Option<i64>,
        limit: Option<u32>,
    ) -> Result<Vec<SentNotificationView>, NotificationError> {
        let (sender, _) = sender_of(viewer, self.is_verified_caretaker(viewer))?;
        let limit = limit.unwrap_or(PAGE_DEFAULT).clamp(1, PAGE_MAX);
        // The Master sees every notification sent in the Building.
        let only = (!viewer.is_master()).then_some(sender.as_str());
        let rows = self
            .store
            .sent_notifications(only, before, limit)
            .map_err(|_| NotificationError::Storage)?;
        Ok(rows
            .into_iter()
            .map(SentNotificationView::from_row)
            .collect())
    }

    /// `GET /notifications/:id/recipients`: who a notification went to and
    /// who it reached. Its sender sees its own; the Master sees every one.
    pub fn notification_recipients(
        &self,
        viewer: &RequestAuthority,
        id: i64,
    ) -> Result<Vec<NotificationRecipientRow>, NotificationError> {
        let (sender, _) = sender_of(viewer, self.is_verified_caretaker(viewer))?;
        let owner = self
            .store
            .notification_sender(id)
            .map_err(|_| NotificationError::Storage)?
            .ok_or(NotificationError::NotFound)?;
        if owner != sender && !viewer.is_master() {
            return Err(NotificationError::NotFound);
        }
        self.store
            .notification_recipients(id)
            .map_err(|_| NotificationError::Storage)
    }
}
