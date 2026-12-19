//! What this process itself is doing for the backups, so that a row left `running` by an earlier one is told apart.

use std::collections::BTreeSet;
use std::sync::Mutex;

use crate::sync::RecoverMutex;

static HERE: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());

/// A backup (by its id) that goes on in this process, until this is dropped.
pub(super) struct Here(String);

impl Here {
    /// `None` when it goes on already.
    pub(super) fn enter(what: String) -> Option<Self> {
        // `then`, not `then_some`: one made for nothing is dropped, and its
        // drop takes the lock that is held here.
        HERE.lock_or_recover()
            .insert(what.clone())
            .then(|| Self(what))
    }

    pub(super) fn goes_on(what: &str) -> bool {
        HERE.lock_or_recover().contains(what)
    }
}

impl Drop for Here {
    fn drop(&mut self) {
        HERE.lock_or_recover().remove(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::Here;

    /// With a time limit: what it guards against is a lock taken twice.
    #[test]
    fn the_same_thing_is_entered_once_and_asking_again_answers_at_once() {
        let (said, hear) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let name = || "the same backup".to_string();
            let first = Here::enter(name());
            let second = Here::enter(name()).is_some();
            let goes_on = Here::goes_on(&name());
            drop(first);
            let after = Here::goes_on(&name());
            let again = Here::enter(name()).is_some();
            said.send((second, goes_on, after, again)).unwrap();
        });
        let heard = hear.recv_timeout(std::time::Duration::from_secs(5));
        assert_eq!(heard, Ok((false, true, false, true)), "it answers in time");
    }
}
