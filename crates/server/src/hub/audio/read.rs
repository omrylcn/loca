//! What the audio channel reads of a person or a right: yes, no, or unread (the store could not answer), never one taken for another.
//!
//! A store error read as "no" put people out of calls and meetings three
//! times (review 1 S2, review 2 S6, review 3 M1): the type was the fault,
//! not one call site. Every read of a person or right the audio channel
//! makes answers a [`Read`], and nothing here turns `Unread` into `No`:
//! each caller writes out what an unread means for it (a Meeting answers
//! `unavailable` and releases nothing; the socket sweep keeps the socket;
//! a call goes on).
//!
//! A closure handed a `Read`'s value can read the store through anything it
//! captures, and a two-state read there is the old fault again (review 4,
//! M1; review 5, nit 5). So the type takes no closure but a plain `fn`
//! ([`Read::filter`], which captures nothing and so reads nothing), and a
//! value is taken out in straight-line code with [`yes!`]: on `No` or
//! `Unread` it returns that answer from the enclosing function, and every
//! read after it is a `Read` of its own, in plain sight.

/// A read that can fail: the store answered yes (with what it read), no,
/// or could not answer (`Unread`, with why).
#[must_use]
#[derive(Debug)]
pub(crate) enum Read<T> {
    Yes(T),
    No,
    Unread(String),
}

impl<T> Read<T> {
    /// A store read: `Ok(Some)` yes, `Ok(None)` no, an error unread, named
    /// by `what` was being read.
    pub(crate) fn of<E: std::fmt::Display>(what: &str, read: Result<Option<T>, E>) -> Self {
        match read {
            Ok(Some(value)) => Read::Yes(value),
            Ok(None) => Read::No,
            Err(error) => Read::Unread(format!("{what}: {error}")),
        }
    }

    /// The value of a yes; a no or an unread as an answer of any other
    /// `Read` type (what [`yes!`] returns).
    pub(crate) fn yes(self) -> Result<T, NotYes> {
        match self {
            Read::Yes(value) => Ok(value),
            Read::No => Err(NotYes::No),
            Read::Unread(why) => Err(NotYes::Unread(why)),
        }
    }

    /// A yes that fails `keep` is a no; an unread stays unread. `keep` is a
    /// plain `fn` of what was read: it can capture nothing, so it reads
    /// nothing.
    pub(crate) fn filter(self, keep: fn(&T) -> bool) -> Self {
        match self {
            Read::Yes(value) if keep(&value) => Read::Yes(value),
            Read::Yes(_) => Read::No,
            other => other,
        }
    }
}

/// A `Read` that was not a yes: the answer it carries on.
pub(crate) enum NotYes {
    No,
    Unread(String),
}

impl<U> From<NotYes> for Read<U> {
    fn from(not: NotYes) -> Self {
        match not {
            NotYes::No => Read::No,
            NotYes::Unread(why) => Read::Unread(why),
        }
    }
}

/// The value of a `Read` that is a yes; otherwise return its no or unread
/// from the enclosing function, which answers a `Read`.
macro_rules! yes {
    ($read:expr) => {
        match $read.yes() {
            Ok(value) => value,
            Err(not) => return not.into(),
        }
    };
}
pub(crate) use yes;

#[cfg(test)]
mod tests {
    use super::Read;

    fn doubled(read: Read<u8>) -> Read<u8> {
        let n = yes!(read.filter(|_| true));
        Read::Yes(n * 2)
    }

    #[test]
    fn an_unread_stays_unread_through_every_step() {
        let failed: Result<Option<u8>, &str> = Err("disk I/O error");
        let read = doubled(Read::of("a person", failed));
        assert!(matches!(read, Read::Unread(why) if why == "a person: disk I/O error"));
        assert!(matches!(doubled(Read::Yes(2)), Read::Yes(4)));
        assert!(matches!(doubled(Read::No), Read::No));
        assert!(matches!(Read::of("x", Ok::<_, &str>(None::<u8>)), Read::No));
        assert!(matches!(Read::Yes(3).filter(|n| *n > 5), Read::No));
    }
}
