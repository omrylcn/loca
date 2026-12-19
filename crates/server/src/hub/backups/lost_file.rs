//! What the Master is told of a file that keeps a backup from being whole: which file, where, whose, and what repairs it.
//!
//! The store of files is by content: whoever sends the same bytes again puts
//! the file back, wherever they send it. So the Master is told the file's
//! name, its loca, who sent it and when.
//!
//! Not so for a conversation the Master has no path to (PRINCIPLES "Birebir",
//! and a person's own loca; `KindPolicy::closed_to_master`): of its file the
//! Master learns that it is lost, the day it was sent and its hash, nothing
//! of its name, its people or its loca. A file that is in such a one and in
//! an open loca too is told by the open one, and the other is not mentioned.

use super::take::{file_place, FileFault};
use crate::hub::loca_kind::Removal;
use crate::hub::loca_removal::copies::shorten;
use crate::hub::Hub;
use crate::kept_zips::utc;
use crate::store::backups::file_uses::{FileShare, FileUses};
use crate::sync::RecoverMutex;

/// The longest a name or a title is told.
const NAME_MAX: usize = 80;

fn what_is_wrong(fault: FileFault) -> String {
    match fault {
        FileFault::Missing => "is missing on the server".into(),
        FileFault::Damaged => "is damaged on the server".into(),
        FileFault::Unreadable(kind) => format!("cannot be read on the server ({kind})"),
        FileFault::NotAFile => "is gone from the server: a link or a folder is in its place".into(),
    }
}

fn minute(ms: u64) -> String {
    utc(ms)[..16].to_string()
}

impl Hub {
    /// The whole sentence for a failed backup's row.
    pub(super) fn lost_file(&self, sha: &str, fault: FileFault) -> String {
        let uses = self.store.file_uses(sha).unwrap_or_else(|error| {
            tracing::error!(%error, "backup: what names a lost file could not be read");
            FileUses::default()
        });
        let wrong = what_is_wrong(fault);
        let place = file_place(sha);
        // Something in the way must go first; then the way is the same.
        let first = match fault {
            FileFault::NotAFile => "First whoever runs the server takes away what is there. ",
            _ => "",
        };
        let (open, closed): (Vec<_>, Vec<_>) = uses
            .shares
            .iter()
            .partition(|share| !self.loca_policy(&share.room).closed_to_master);
        let (what, repair) = if let Some(share) = open.first() {
            (self.open_file(share), self.open_repair(&open))
        } else if let Some(name) = &uses.picture_of {
            (
                format!("The profile picture of {}", shorten(name, NAME_MAX)),
                "They choose the picture again and it is repaired.".to_string(),
            )
        } else if let Some(share) = closed.first() {
            (
                format!(
                    "A file in a private conversation, sent on {} UTC,",
                    &utc(share.sent_at)[..10]
                ),
                "Whoever sent it can send the same file again and it is repaired.".to_string(),
            )
        } else if let Some(at) = uses.waiting_since {
            (
                format!(
                    "A file uploaded on {} UTC and not sent in a message yet",
                    &utc(at)[..10]
                ),
                "It goes by itself when it is not sent; then back up again.".to_string(),
            )
        } else {
            (
                "A file that nothing names any more".to_string(),
                "It goes by itself; then back up again.".to_string(),
            )
        };
        format!(
            "{what} {wrong}, so the backup would not be whole. {first}{repair} Its place on the server: {place}."
        )
    }

    fn open_file(&self, share: &FileShare) -> String {
        format!(
            "The file \"{}\" in the loca {}, sent by {} on {} UTC,",
            shorten(&share.name, NAME_MAX),
            self.loca_in_words(&share.room),
            shorten(&share.sender, NAME_MAX),
            minute(share.sent_at)
        )
    }

    /// `"Design review" (#design-review)`, or `#design-review`.
    fn loca_in_words(&self, room: &str) -> String {
        let title = self
            .rooms
            .lock_or_recover()
            .get(room)
            .and_then(|r| r.settings.title.clone());
        match title {
            Some(title) => format!("\"{}\" (#{room})", shorten(&title, NAME_MAX)),
            None => format!("#{room}"),
        }
    }

    fn open_repair(&self, open: &[&FileShare]) -> String {
        let deletable = open
            .iter()
            .all(|share| self.loca_policy(&share.room).removal == Removal::Allowed);
        let others = open.len() - 1;
        let mut repair = String::new();
        if others > 0 {
            let rooms: Vec<String> = open[1..]
                .iter()
                .take(3)
                .map(|share| format!("#{}", share.room))
                .collect();
            let more = match others.saturating_sub(3) {
                0 => String::new(),
                n => format!(" and {n} more"),
            };
            repair.push_str(&format!("It is in {}{more} too. ", rooms.join(", ")));
        }
        repair.push_str("Send the same file there again, or in any loca, and it is repaired");
        repair.push_str(match (deletable, others) {
            (false, _) => ".",
            (true, 0) => "; or delete the loca.",
            (true, _) => "; or delete those locas.",
        });
        repair
    }
}
