//! What a poll shows at a time: to everyone (counts; names only in a named poll) and to one reader (their own ballot too).
//!
//! Who added an option is a name like a voter's: told in a named poll only.

use protocol::{Poll, PollOption, PollView};

use crate::store::messages::polls::{PollRecord, StoredPoll};

/// When the poll closed, as read at `now`: its close, else its time once
/// passed (before the sweep has closed it).
pub(super) fn closed_at(record: &PollRecord, now: u64) -> Option<u64> {
    record
        .closed_at
        .or(record.closes_at.filter(|at| *at <= now))
}

/// The poll as everyone sees it: never who voted for what, or who added an
/// option, in an anonymous poll, and never anyone's own choice.
pub(super) fn public(stored: &StoredPoll, now: u64) -> Poll {
    let record = &stored.record;
    let options = record
        .options
        .iter()
        .enumerate()
        .map(|(index, text)| {
            let index = index as u32;
            let chose: Vec<String> = stored
                .ballots
                .iter()
                .filter(|ballot| ballot.choices.contains(&index))
                .map(|ballot| ballot.voter.clone())
                .collect();
            let added_by = stored
                .added
                .iter()
                .find(|added| added.option == index)
                .filter(|_| !record.anonymous)
                .map(|added| added.adder.clone());
            PollOption {
                text: text.clone(),
                count: chose.len() as u32,
                voters: (!record.anonymous).then_some(chose),
                added_by,
            }
        })
        .collect();
    Poll {
        id: record.id,
        room: record.room.clone(),
        question: record.question.clone(),
        options,
        multiple: record.multiple,
        anonymous: record.anonymous,
        opened_by: record.opened_by.clone(),
        opened_at: record.opened_at,
        closes_at: record.closes_at,
        closed_at: closed_at(record, now),
        closed_by: record.closed_by.clone(),
        voters: stored.ballots.len() as u32,
    }
}

/// The poll as the reader whose operation key is `key` sees it: everyone's
/// view, that reader's own ballot, and whether they added an option.
pub(super) fn for_reader(stored: &StoredPoll, key: &str, now: u64) -> PollView {
    let mine = stored
        .ballots
        .iter()
        .find(|ballot| ballot.voter_key == key)
        .map(|ballot| ballot.choices.clone());
    PollView {
        poll: public(stored, now),
        voted: mine.is_some(),
        mine: mine.unwrap_or_default(),
        added: stored.added.iter().any(|added| added.adder_key == key),
    }
}
