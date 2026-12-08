//! Free keys on disk: keys the Master generated for nobody yet, and the requests their holders make to be matched to an account.
//!
//! A free key is not a credential: it lives in its own table, so no
//! authority path (sessions, sockets, invites, `whoami`) can find it, and it
//! opens nothing until it is claimed. Claiming writes a credential with the
//! same hash, so its holder keeps using the key they were given. Every claim
//! is one IMMEDIATE transaction that re-reads the key, the address and the
//! request it acts on, so two claims of one key, or an approval racing a
//! revoke, cannot both take effect.

use rusqlite::{params, OptionalExtension, Transaction};

use super::emails::{account_in, holder_in, write_email, AccountState, EmailHolder};
use super::identity::{insert_member_record, MemberIds};
use super::keys::given_key_label_for;
use super::notifications::{insert_notification, NewNotification, NotificationRow};
use super::smasters::{insert_smaster, SmasterIds};
use super::{
    hashed_id, new_principal_id, random_token, secret_hash, BuildingRole, KeyRecord, MemberRecord,
    SmasterRecord, Store,
};

/// New tables only: an older database opens with no free key and no request.
pub(super) const SCHEMA: &str = r#"
    CREATE TABLE IF NOT EXISTS free_keys (
        id TEXT PRIMARY KEY,
        secret_hash TEXT NOT NULL UNIQUE,
        fingerprint TEXT NOT NULL,
        role TEXT NOT NULL CHECK (role IN ('smaster', 'member')),
        issued_by_principal TEXT,
        issued_at INTEGER NOT NULL,
        use_by INTEGER NOT NULL,
        claimed_at INTEGER,
        claimed_by_principal TEXT,
        revoked_at INTEGER
    );
    CREATE TABLE IF NOT EXISTS free_key_requests (
        id TEXT PRIMARY KEY,
        free_key_id TEXT NOT NULL REFERENCES free_keys(id),
        email TEXT NOT NULL,
        account_id TEXT NOT NULL,
        username TEXT,
        matched_by TEXT NOT NULL DEFAULT 'email' CHECK (matched_by IN ('email', 'username')),
        created_at INTEGER NOT NULL,
        expires_at INTEGER NOT NULL,
        decision TEXT CHECK (decision IN ('approved', 'refused', 'expired', 'withdrawn')),
        decided_at INTEGER,
        decided_by_principal TEXT
    );
    CREATE UNIQUE INDEX IF NOT EXISTS free_key_requests_one_open
        ON free_key_requests(free_key_id) WHERE decision IS NULL;
"#;

/// One free key, by the hash of the key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FreeKey {
    pub id: String,
    /// `smaster` or `member`: the rank a new account made with it gets.
    pub role: String,
    pub fingerprint: String,
    pub secret_hash: String,
    pub issued_by_principal: Option<String>,
    pub issued_at: u64,
    pub use_by: u64,
    /// The account it was bound to, once claimed.
    pub claimed_by: Option<String>,
    pub revoked: bool,
}

impl FreeKey {
    /// Unclaimed, unrevoked and within its use-by.
    pub fn claimable(&self, now: u64) -> bool {
        self.claimed_by.is_none() && !self.revoked && now < self.use_by
    }
}

/// A request to match a free key to an account: the one the typed address
/// belongs to (`matched_by` `email`), or the one wearing the username the
/// visitor says is theirs (`username`; `email` is then the address they
/// typed, which no account holds).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyRequest {
    pub id: String,
    pub free_key_id: String,
    pub email: String,
    pub account_id: String,
    /// The username the visitor chose (asked when the account was removed).
    pub username: Option<String>,
    pub matched_by: String,
    pub created_at: u64,
    pub expires_at: u64,
    /// `approved`, `refused` or `expired`; `None` while open.
    pub decision: Option<String>,
    pub key_role: String,
    pub key_issued_at: u64,
    /// Who generated the key (a principal id).
    pub key_issued_by: Option<String>,
}

/// A notice written in the same transaction as what it tells about, from
/// the server itself, to one person.
pub struct Notice<'a> {
    pub to: &'a str,
    pub audience: &'a str,
    pub title: &'a str,
    pub body: &'a str,
}

/// A new account made at the door with a free key.
pub struct NewAccount<'a> {
    pub free_key_id: &'a str,
    pub name: &'a str,
    pub email: &'a str,
    /// The membership's `admitted_by` (a member account).
    pub admitted_by: &'a str,
    pub at: u64,
    pub notice: Option<Notice<'a>>,
}

/// The account a free key became.
#[derive(Debug, Clone)]
pub enum Created {
    Smaster(SmasterRecord),
    Member(MemberRecord),
}

impl Created {
    pub fn principal_id(&self) -> Option<&str> {
        match self {
            Created::Smaster(record) => Some(&record.principal_id),
            Created::Member(record) => record.principal_id.as_deref(),
        }
    }
}

/// What a claim did.
#[derive(Debug, Clone)]
pub enum Claimed {
    /// The account, and the notice stored with it.
    Created {
        created: Box<Created>,
        notice: Option<NotificationRow>,
    },
    /// The key was claimed, revoked or expired meanwhile.
    KeyGone,
    /// The address was taken meanwhile.
    EmailTaken,
}

/// A request to file.
pub struct NewRequest<'a> {
    pub free_key_id: &'a str,
    pub email: &'a str,
    pub account_id: &'a str,
    pub username: Option<&'a str>,
    /// `email` or `username` (see `KeyRequest`).
    pub matched_by: &'a str,
    pub at: u64,
    pub expires_at: u64,
    pub notice: Option<Notice<'a>>,
}

/// What filing did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Filed {
    /// Filed, with the Master's notice as stored.
    Asked(Option<NotificationRow>),
    /// A request for this key is open already; nothing was filed.
    Open,
    /// The key filed as many requests as one key may (`KEY_REQUESTS_PER_KEY`).
    TooMany,
    KeyGone,
}

/// How many requests one free key may file in its life. A holder who cancels
/// and asks again sends the Master a new notice each time; this bounds it.
pub const KEY_REQUESTS_PER_KEY: i64 = 5;

/// The Master's answer to a request.
pub struct Decision<'a> {
    pub request_id: &'a str,
    pub by_principal: &'a str,
    pub at: u64,
    pub approve: bool,
    /// For an approval: a new account, when the address belongs to a removed
    /// one (`name`, `admitted_by`).
    pub new_account: Option<(&'a str, &'a str)>,
    /// For an approval binding the key to the account: what it is told.
    pub notice: Option<Notice<'a>>,
}

/// What deciding did.
#[derive(Debug, Clone)]
pub enum Decided {
    /// Bound to the account `principal_id`, named `name`; `email` is the
    /// address the account has now, `recorded` whether the request's own
    /// became it; `notice` the notice it was given, as stored.
    Bound {
        principal_id: String,
        name: String,
        email: Option<String>,
        recorded: bool,
        notice: Option<NotificationRow>,
    },
    /// A new account was made and given the address.
    Created(Created),
    Refused,
    /// Decided before (`approved`, `refused` or `expired`): nothing changed.
    Already(String),
    NoSuchRequest,
    /// The account cannot take a key now (suspended, removed meanwhile, or
    /// the address moved away from it): nothing changed.
    AccountNotLive(Option<AccountState>),
    /// A free key is never bound to the Master.
    TheMaster,
    /// The account is an agent's: a free key is a person's.
    NotAPerson,
    /// The key was revoked or claimed meanwhile.
    KeyGone,
}

const FREE_KEY_COLUMNS: &str = "id, role, fingerprint, secret_hash, issued_by_principal, issued_at,
     use_by, claimed_by_principal, revoked_at IS NOT NULL";

fn free_key_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<FreeKey> {
    Ok(FreeKey {
        id: row.get(0)?,
        role: row.get(1)?,
        fingerprint: row.get(2)?,
        secret_hash: row.get(3)?,
        issued_by_principal: row.get(4)?,
        issued_at: row.get::<_, i64>(5)? as u64,
        use_by: row.get::<_, i64>(6)? as u64,
        claimed_by: row.get(7)?,
        revoked: row.get(8)?,
    })
}

fn free_key_by_id(tx: &Transaction<'_>, id: &str) -> rusqlite::Result<Option<FreeKey>> {
    tx.query_row(
        &format!("SELECT {FREE_KEY_COLUMNS} FROM free_keys WHERE id = ?1"),
        params![id],
        free_key_row,
    )
    .optional()
}

const REQUEST_COLUMNS: &str =
    "r.id, r.free_key_id, r.email, r.account_id, r.username, r.created_at,
     r.expires_at, r.decision, k.role, k.issued_at, r.matched_by, k.issued_by_principal";

fn request_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<KeyRequest> {
    Ok(KeyRequest {
        id: row.get(0)?,
        free_key_id: row.get(1)?,
        email: row.get(2)?,
        account_id: row.get(3)?,
        username: row.get(4)?,
        created_at: row.get::<_, i64>(5)? as u64,
        expires_at: row.get::<_, i64>(6)? as u64,
        decision: row.get(7)?,
        key_role: row.get(8)?,
        key_issued_at: row.get::<_, i64>(9)? as u64,
        matched_by: row.get(10)?,
        key_issued_by: row.get(11)?,
    })
}

/// Close the requests whose time ran out while nobody decided them.
fn expire_requests(tx: &Transaction<'_>, now: u64) -> rusqlite::Result<()> {
    tx.execute(
        "UPDATE free_key_requests SET decision = 'expired', decided_at = ?1
         WHERE decision IS NULL AND expires_at <= ?1",
        params![now as i64],
    )
    .map(|_| ())
}

fn notify(tx: &Transaction<'_>, notice: &Notice<'_>, at: u64) -> rusqlite::Result<NotificationRow> {
    insert_notification(
        tx,
        &NewNotification {
            sender_principal: "loca",
            sender_name: "Loca",
            audience: notice.audience,
            title: notice.title,
            body: notice.body,
            created_at: at,
        },
        &[notice.to.to_string()],
    )
}

/// Write the account a free key becomes, inside `tx`: the principal with
/// the key's rank, the key as its first credential (by its hash), the
/// address, and the key marked claimed by it.
fn create_account(
    tx: &Transaction<'_>,
    key: &FreeKey,
    name: &str,
    email: &str,
    admitted_by: &str,
    at: u64,
) -> rusqlite::Result<Created> {
    let created = if key.role == "smaster" {
        let ids = SmasterIds::for_free_key(&key.secret_hash, &key.fingerprint);
        Created::Smaster(insert_smaster(tx, &ids, name, at)?)
    } else {
        let source = format!("free:{}", key.secret_hash);
        let ids = MemberIds {
            secret_hash: key.secret_hash.clone(),
            id: hashed_id("mbid_", &source),
            principal_id: new_principal_id(),
            credential_id: hashed_id("cr_", &source),
            fingerprint: key.fingerprint.clone(),
            minted: true,
        };
        let mut record = MemberRecord {
            id: ids.id.clone(),
            secret_hash: ids.secret_hash.clone(),
            principal_id: None,
            name: name.to_string(),
            kind: "user".into(),
            joined_at: at,
            admitted_by: admitted_by.to_string(),
        };
        let principal = insert_member_record(tx, "members", &ids, &record, None, "Member access")?;
        record.principal_id = Some(principal);
        Created::Member(record)
    };
    let principal = created.principal_id().unwrap_or_default().to_string();
    write_email(tx, &principal, email, None, at)?;
    mark_claimed(tx, &key.id, &principal, at)?;
    Ok(created)
}

fn mark_claimed(
    tx: &Transaction<'_>,
    key_id: &str,
    principal: &str,
    at: u64,
) -> rusqlite::Result<()> {
    tx.execute(
        "UPDATE free_keys SET claimed_at = ?2, claimed_by_principal = ?3 WHERE id = ?1",
        params![key_id, at as i64, principal],
    )
    .map(|_| ())
}

impl Store {
    /// Record a free key minted now; the key itself is not stored. Its
    /// ledger id (`fk_`) is derived from it, like a Smaster code's `smid_`.
    pub fn add_free_key(
        &self,
        key: &str,
        role: &str,
        by_principal: Option<&str>,
        at: u64,
        use_by: u64,
    ) -> rusqlite::Result<FreeKey> {
        let Some(c) = self.conn() else {
            return Err(rusqlite::Error::InvalidQuery);
        };
        let record = FreeKey {
            id: hashed_id("fk_", &format!("free:{key}")),
            role: role.to_string(),
            fingerprint: super::keys::fingerprint(key),
            secret_hash: secret_hash(key),
            issued_by_principal: by_principal.map(str::to_string),
            issued_at: at,
            use_by,
            claimed_by: None,
            revoked: false,
        };
        c.execute(
            "INSERT INTO free_keys (id, secret_hash, fingerprint, role, issued_by_principal,
                                    issued_at, use_by, claimed_at, claimed_by_principal, revoked_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, NULL, NULL, NULL)",
            params![
                record.id,
                record.secret_hash,
                record.fingerprint,
                record.role,
                record.issued_by_principal,
                at as i64,
                use_by as i64
            ],
        )?;
        Ok(record)
    }

    /// The free key `key` is, in whatever state; `None` when it is none.
    pub fn free_key(&self, key: &str) -> rusqlite::Result<Option<FreeKey>> {
        let Some(c) = self.conn() else {
            return Ok(None);
        };
        c.query_row(
            &format!("SELECT {FREE_KEY_COLUMNS} FROM free_keys WHERE secret_hash = ?1"),
            params![secret_hash(key)],
            free_key_row,
        )
        .optional()
    }

    /// The newest request for a free key, its time checked first.
    pub fn latest_key_request(
        &self,
        free_key_id: &str,
        now: u64,
    ) -> rusqlite::Result<Option<KeyRequest>> {
        let Some(mut c) = self.conn() else {
            return Ok(None);
        };
        let tx = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        expire_requests(&tx, now)?;
        let latest = tx
            .query_row(
                &format!(
                    "SELECT {REQUEST_COLUMNS} FROM free_key_requests r
                     JOIN free_keys k ON k.id = r.free_key_id
                     WHERE r.free_key_id = ?1 ORDER BY r.created_at DESC, r.rowid DESC LIMIT 1"
                ),
                params![free_key_id],
                request_row,
            )
            .optional()?;
        tx.commit()?;
        Ok(latest)
    }

    /// Did the Master refuse this key for this address (`email`: asked by
    /// address) or for this account (`username`: asked by name) before?
    pub fn key_refused_for(
        &self,
        free_key_id: &str,
        matched_by: &str,
        value: &str,
    ) -> rusqlite::Result<bool> {
        let Some(c) = self.conn() else {
            return Ok(false);
        };
        c.query_row(
            "SELECT EXISTS(SELECT 1 FROM free_key_requests
                           WHERE free_key_id = ?1 AND matched_by = ?2 AND decision = 'refused'
                             AND (CASE ?2 WHEN 'email' THEN email ELSE account_id END) = ?3)",
            params![free_key_id, matched_by, value],
            |row| row.get(0),
        )
    }

    /// Make the account a free key becomes at the door, in one transaction
    /// that re-reads the key and the address: a key claimed, revoked or past
    /// its use-by meanwhile, or an address taken meanwhile, makes nothing.
    pub fn claim_free_key(&self, claim: &NewAccount<'_>) -> rusqlite::Result<Claimed> {
        let Some(mut c) = self.conn() else {
            return Ok(Claimed::KeyGone);
        };
        let tx = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let Some(key) = free_key_by_id(&tx, claim.free_key_id)?.filter(|k| k.claimable(claim.at))
        else {
            return Ok(Claimed::KeyGone);
        };
        let open: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM free_key_requests
                           WHERE free_key_id = ?1 AND decision IS NULL AND expires_at > ?2)",
            params![key.id, claim.at as i64],
            |row| row.get(0),
        )?;
        if open {
            return Ok(Claimed::KeyGone);
        }
        if holder_in(&tx, claim.email)?.is_some() {
            return Ok(Claimed::EmailTaken);
        }
        let created = create_account(
            &tx,
            &key,
            claim.name,
            claim.email,
            claim.admitted_by,
            claim.at,
        )?;
        let notice = match &claim.notice {
            Some(notice) => Some(notify(&tx, notice, claim.at)?),
            None => None,
        };
        tx.commit()?;
        Ok(Claimed::Created {
            created: Box::new(created),
            notice,
        })
    }

    /// File a request to match a free key to the account holding an
    /// address, with the Master's notice, unless one is open for that key.
    pub fn file_key_request(&self, request: &NewRequest<'_>) -> rusqlite::Result<Filed> {
        let Some(mut c) = self.conn() else {
            return Ok(Filed::KeyGone);
        };
        let tx = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        expire_requests(&tx, request.at)?;
        let key = free_key_by_id(&tx, request.free_key_id)?;
        if !key.is_some_and(|k| k.claimable(request.at)) {
            return Ok(Filed::KeyGone);
        }
        let open: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM free_key_requests WHERE free_key_id = ?1 AND decision IS NULL)",
            params![request.free_key_id],
            |row| row.get(0),
        )?;
        if open {
            return Ok(Filed::Open);
        }
        let filed: i64 = tx.query_row(
            "SELECT COUNT(*) FROM free_key_requests WHERE free_key_id = ?1",
            params![request.free_key_id],
            |row| row.get(0),
        )?;
        if filed >= KEY_REQUESTS_PER_KEY {
            return Ok(Filed::TooMany);
        }
        tx.execute(
            "INSERT INTO free_key_requests (id, free_key_id, email, account_id, username,
                                            matched_by, created_at, expires_at, decision,
                                            decided_at, decided_by_principal)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, NULL, NULL, NULL)",
            params![
                random_token("kr_", 12),
                request.free_key_id,
                request.email,
                request.account_id,
                request.username,
                request.matched_by,
                request.at as i64,
                request.expires_at as i64
            ],
        )?;
        let notice = match &request.notice {
            Some(notice) => Some(notify(&tx, notice, request.at)?),
            None => None,
        };
        tx.commit()?;
        Ok(Filed::Asked(notice))
    }

    /// The open requests, oldest first, each with the account it names as
    /// it stands now: for a request by address, the account that address is
    /// on (`None` when the address left it); for one by username, that one.
    pub fn open_key_requests(
        &self,
        now: u64,
    ) -> rusqlite::Result<Vec<(KeyRequest, Option<EmailHolder>)>> {
        let Some(mut c) = self.conn() else {
            return Ok(Vec::new());
        };
        let tx = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        expire_requests(&tx, now)?;
        let requests: Vec<KeyRequest> = tx
            .prepare(&format!(
                "SELECT {REQUEST_COLUMNS} FROM free_key_requests r
                 JOIN free_keys k ON k.id = r.free_key_id
                 WHERE r.decision IS NULL ORDER BY r.created_at, r.rowid"
            ))?
            .query_map([], request_row)?
            .collect::<rusqlite::Result<_>>()?;
        let mut out = Vec::with_capacity(requests.len());
        for request in requests {
            let holder = named_account(&tx, &request)?;
            out.push((request, holder));
        }
        tx.commit()?;
        Ok(out)
    }

    /// One request by id, its time checked first.
    pub fn key_request(&self, id: &str, now: u64) -> rusqlite::Result<Option<KeyRequest>> {
        let Some(mut c) = self.conn() else {
            return Ok(None);
        };
        let tx = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        expire_requests(&tx, now)?;
        let request = tx
            .query_row(
                &format!(
                    "SELECT {REQUEST_COLUMNS} FROM free_key_requests r
                     JOIN free_keys k ON k.id = r.free_key_id WHERE r.id = ?1"
                ),
                params![id],
                request_row,
            )
            .optional()?;
        tx.commit()?;
        Ok(request)
    }

    /// The account a request names, as it stands now (`named_account`).
    pub fn account_named_by(&self, request: &KeyRequest) -> rusqlite::Result<Option<EmailHolder>> {
        let Some(c) = self.conn() else {
            return Ok(None);
        };
        named_account(&c, request)
    }

    /// The Master's answer, in one IMMEDIATE transaction that re-reads the
    /// request, the key and the address. Deciding twice changes nothing the
    /// second time (`Already`).
    pub fn decide_key_request(&self, decision: &Decision<'_>) -> rusqlite::Result<Decided> {
        let Some(mut c) = self.conn() else {
            return Ok(Decided::NoSuchRequest);
        };
        let tx = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        expire_requests(&tx, decision.at)?;
        let Some(request) = tx
            .query_row(
                &format!(
                    "SELECT {REQUEST_COLUMNS} FROM free_key_requests r
                     JOIN free_keys k ON k.id = r.free_key_id WHERE r.id = ?1"
                ),
                params![decision.request_id],
                request_row,
            )
            .optional()?
        else {
            return Ok(Decided::NoSuchRequest);
        };
        if let Some(done) = request.decision {
            tx.commit()?;
            return Ok(Decided::Already(done));
        }
        let close = |tx: &Transaction<'_>, outcome: &str| {
            tx.execute(
                "UPDATE free_key_requests SET decision = ?2, decided_at = ?3,
                        decided_by_principal = ?4 WHERE id = ?1",
                params![
                    request.id,
                    outcome,
                    decision.at as i64,
                    decision.by_principal
                ],
            )
        };
        if !decision.approve {
            close(&tx, "refused")?;
            tx.commit()?;
            return Ok(Decided::Refused);
        }
        let Some(key) = free_key_by_id(&tx, &request.free_key_id)?
            .filter(|k| k.claimed_by.is_none() && !k.revoked)
        else {
            return Ok(Decided::KeyGone);
        };
        let holder = named_account(&tx, &request)?;
        let mut outcome = match (&holder, decision.new_account) {
            (Some(holder), _) if holder.role == BuildingRole::Master => {
                return Ok(Decided::TheMaster)
            }
            (Some(holder), _) if !holder.human => return Ok(Decided::NotAPerson),
            (Some(holder), _) if holder.state == AccountState::Active => {
                bind_key(&tx, &key, &holder.principal_id, decision.at)?;
                // Asked by username: the address typed becomes theirs when
                // they have none and nobody holds it; one they have stays.
                let recorded = request.matched_by == "username"
                    && holder.email.is_none()
                    && holder_in(&tx, &request.email)?.is_none();
                if recorded {
                    write_email(&tx, &holder.principal_id, &request.email, None, decision.at)?;
                }
                Decided::Bound {
                    principal_id: holder.principal_id.clone(),
                    name: holder.display_name.clone(),
                    email: if recorded {
                        Some(request.email.clone())
                    } else {
                        holder.email.clone()
                    },
                    recorded,
                    notice: None,
                }
            }
            (Some(holder), Some((name, admitted_by))) if holder.state == AccountState::Removed => {
                tx.execute(
                    "DELETE FROM principal_emails WHERE principal_id = ?1",
                    params![holder.principal_id],
                )?;
                Decided::Created(create_account(
                    &tx,
                    &key,
                    name,
                    &request.email,
                    admitted_by,
                    decision.at,
                )?)
            }
            (holder, _) => return Ok(Decided::AccountNotLive(holder.as_ref().map(|h| h.state))),
        };
        close(&tx, "approved")?;
        if let (Decided::Bound { notice: told, .. }, Some(notice)) =
            (&mut outcome, &decision.notice)
        {
            *told = Some(notify(&tx, notice, decision.at)?);
        }
        tx.commit()?;
        Ok(outcome)
    }

    /// Close the open request of a free key at its holder's word
    /// (`withdrawn`). False when none is open.
    pub fn withdraw_key_request(&self, free_key_id: &str, at: u64) -> rusqlite::Result<bool> {
        let Some(c) = self.conn() else {
            return Ok(false);
        };
        let closed = c.execute(
            "UPDATE free_key_requests SET decision = 'withdrawn', decided_at = ?2
             WHERE free_key_id = ?1 AND decision IS NULL",
            params![free_key_id, at as i64],
        )?;
        Ok(closed > 0)
    }

    /// Revoke an unclaimed free key by its ledger id, closing any request
    /// open on it. False when it is claimed, revoked already or unknown.
    pub fn revoke_free_key(
        &self,
        id: &str,
        by_principal: Option<&str>,
        at: u64,
    ) -> rusqlite::Result<bool> {
        let Some(mut c) = self.conn() else {
            return Ok(false);
        };
        let tx = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let ended = tx.execute(
            "UPDATE free_keys SET revoked_at = ?2
             WHERE id = ?1 AND revoked_at IS NULL AND claimed_at IS NULL",
            params![id, at as i64],
        )?;
        tx.execute(
            "UPDATE free_key_requests SET decision = 'refused', decided_at = ?2,
                    decided_by_principal = ?3
             WHERE free_key_id = ?1 AND decision IS NULL",
            params![id, at as i64, by_principal],
        )?;
        tx.commit()?;
        Ok(ended > 0)
    }

    /// The ledger's rows for free keys nobody has claimed: unused, expired
    /// or revoked. A claimed one is listed as the key of the account it
    /// became (a Smaster code, a membership, a key the Master gave).
    pub fn free_key_ledger(&self, now: u64) -> rusqlite::Result<Vec<KeyRecord>> {
        let Some(c) = self.conn() else {
            return Ok(Vec::new());
        };
        let mut stmt = c.prepare(&format!(
            "SELECT {FREE_KEY_COLUMNS}, revoked_at FROM free_keys WHERE claimed_at IS NULL"
        ))?;
        let rows = stmt.query_map([], |row| {
            Ok((free_key_row(row)?, row.get::<_, Option<i64>>(9)?))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (key, revoked_at) = row?;
            out.push(KeyRecord {
                id: key.id,
                kind: if key.role == "smaster" {
                    "free_smaster"
                } else {
                    "free_member"
                },
                fingerprint: key.fingerprint,
                for_name: None,
                loca: None,
                issued_by: Some("Master".into()),
                issued_at: key.issued_at,
                use_by: Some(key.use_by),
                used_at: None,
                last_used_at: None,
                revoked_at: revoked_at.map(|at| at as u64),
                state: if key.revoked {
                    "revoked"
                } else if now >= key.use_by {
                    "expired"
                } else {
                    "unused"
                },
            });
        }
        Ok(out)
    }
}

/// The account a request names, as it stands now (see `open_key_requests`).
fn named_account(
    tx: &rusqlite::Connection,
    request: &KeyRequest,
) -> rusqlite::Result<Option<EmailHolder>> {
    if request.matched_by == "username" {
        return account_in(tx, &request.account_id);
    }
    Ok(holder_in(tx, &request.email)?.filter(|holder| holder.principal_id == request.account_id))
}

/// The start-up check: credentials whose account is missing (every
/// credential belongs to an account; a free key is not a credential), and
/// free keys still waiting to be claimed.
pub(super) fn key_upkeep_counts(
    c: &rusqlite::Connection,
    now: u64,
) -> rusqlite::Result<(i64, i64)> {
    let orphans: i64 = c.query_row(
        "SELECT COUNT(*) FROM credentials c
         WHERE NOT EXISTS(SELECT 1 FROM principals p WHERE p.id = c.principal_id)",
        [],
        |row| row.get(0),
    )?;
    let free: i64 = c.query_row(
        "SELECT COUNT(*) FROM free_keys
         WHERE claimed_at IS NULL AND revoked_at IS NULL AND use_by > ?1",
        params![now as i64],
        |row| row.get(0),
    )?;
    Ok((orphans, free))
}

/// Bind a free key to an existing account inside `tx`: a credential with
/// the key's hash, recorded as given by the Master who generated it, so the
/// ledger lists it as that person's key and it can be revoked there.
fn bind_key(
    tx: &Transaction<'_>,
    key: &FreeKey,
    principal_id: &str,
    at: u64,
) -> rusqlite::Result<()> {
    tx.execute(
        "INSERT INTO credentials
         (id, principal_id, label, secret_hash, created_at, issued_by_principal)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![
            hashed_id("cr_", &format!("free:{}", key.secret_hash)),
            principal_id,
            given_key_label_for(&key.fingerprint),
            key.secret_hash,
            at as i64,
            key.issued_by_principal.as_deref().unwrap_or("master")
        ],
    )?;
    mark_claimed(tx, &key.id, principal_id, at)
}
