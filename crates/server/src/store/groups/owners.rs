//! A group's owners on disk: `group_owners` rows, their audit lines, and the old `groups.owner` column kept as their mirror.
//!
//! `group_owners` is the one record of who owns a group. `groups.owner`, the
//! column an older server read, always holds the earliest owner still listed
//! (or NULL), written in the same transaction as every change here; seeding
//! `group_owners` from it at load is therefore idempotent and never brings
//! back an owner who was removed.

use rusqlite::{params, Connection, Transaction};

use super::{log, Store};

/// Set `groups.owner` to the earliest owner still listed, or NULL.
fn mirror_first_owner(c: &Connection, group: &str) -> rusqlite::Result<()> {
    c.execute(
        "UPDATE groups SET owner = (SELECT principal_id FROM group_owners WHERE group_id = ?1
           ORDER BY added_at, rowid LIMIT 1) WHERE id = ?1",
        params![group],
    )?;
    Ok(())
}

/// Make `principal` an owner inside an open transaction, recorded. Returns
/// whether it was not one already.
pub(in crate::store) fn insert_owner(
    tx: &Transaction<'_>,
    group: &str,
    principal: &str,
    by: Option<&str>,
    at: u64,
) -> rusqlite::Result<bool> {
    let added = tx.execute(
        "INSERT OR IGNORE INTO group_owners (group_id, principal_id, added_by, added_at)
         VALUES (?1, ?2, ?3, ?4)",
        params![group, principal, by, at as i64],
    )? > 0;
    if added {
        log(tx, group, "owner_added", Some(principal), by, at)?;
        mirror_first_owner(tx, group)?;
    }
    Ok(added)
}

/// A deleted group keeps no owner: each is recorded as removed.
pub(in crate::store) fn drop_owners(
    tx: &Transaction<'_>,
    group: &str,
    by: Option<&str>,
    at: u64,
) -> rusqlite::Result<()> {
    let owners: Vec<String> = {
        let mut st = tx.prepare("SELECT principal_id FROM group_owners WHERE group_id = ?1")?;
        let rows = st.query_map(params![group], |r| r.get(0))?;
        rows.collect::<rusqlite::Result<_>>()?
    };
    for owner in owners {
        log(tx, group, "owner_removed", Some(&owner), by, at)?;
    }
    tx.execute(
        "DELETE FROM group_owners WHERE group_id = ?1",
        params![group],
    )?;
    mirror_first_owner(tx, group)
}

impl Store {
    /// Every ownership as (group id, principal id), each group's in the
    /// order they were given. Seeds `group_owners` first from the column an
    /// older server kept (a no-op once seeded: see the module comment).
    pub fn load_group_owners(&self) -> rusqlite::Result<Vec<(String, String)>> {
        let Some(c) = self.conn() else {
            return Ok(Vec::new());
        };
        c.execute(
            "INSERT OR IGNORE INTO group_owners (group_id, principal_id, added_by, added_at)
             SELECT id, owner, NULL, created_at FROM groups
             WHERE owner IS NOT NULL AND deleted_at IS NULL",
            [],
        )?;
        let mut st = c.prepare(
            "SELECT group_id, principal_id FROM group_owners ORDER BY group_id, added_at, rowid",
        )?;
        let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        rows.collect()
    }

    /// Make a member of the group one of its owners, recorded.
    pub fn add_group_owner(
        &self,
        group: &str,
        principal: &str,
        by: Option<&str>,
        at: u64,
    ) -> rusqlite::Result<()> {
        self.change_owner(group, principal, None, (by, at))
    }

    /// End one ownership, recorded under `action` (`owner_removed` when a
    /// person ends it, `owner_passed` when a lost rank does).
    pub fn remove_group_owner(
        &self,
        group: &str,
        principal: &str,
        action: &str,
        by: Option<&str>,
        at: u64,
    ) -> rusqlite::Result<()> {
        self.change_owner(group, principal, Some(action), (by, at))
    }

    /// Add `principal` as an owner (`ending: None`) or end its ownership,
    /// logged as `ending`, in one transaction with the mirror column.
    fn change_owner(
        &self,
        group: &str,
        principal: &str,
        ending: Option<&str>,
        (by, at): (Option<&str>, u64),
    ) -> rusqlite::Result<()> {
        let Some(mut c) = self.conn() else {
            return Ok(());
        };
        let tx = c.transaction()?;
        match ending {
            None => {
                insert_owner(&tx, group, principal, by, at)?;
            }
            Some(action) => {
                let removed = tx.execute(
                    "DELETE FROM group_owners WHERE group_id = ?1 AND principal_id = ?2",
                    params![group, principal],
                )?;
                if removed > 0 {
                    log(&tx, group, action, Some(principal), by, at)?;
                    mirror_first_owner(&tx, group)?;
                }
            }
        }
        tx.commit()
    }
}
