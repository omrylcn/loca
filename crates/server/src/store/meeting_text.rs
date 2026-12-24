//! A Meeting's transcript on disk: the `meeting_lines` table, its reads by meeting, cursor and agent's stretches, strike, retention.
//!
//! One row is one line (`protocol::audio::MeetingLine`): what a seat said,
//! a gap, or an event of the transcript or of the agents in the meeting.
//! A meeting is its loca and its `started_at`. Rows move with a renamed
//! loca and go with a deleted one (`ROOM_KEYED_TABLES`), are left out of
//! the loca's archive (`NOT_ARCHIVED`: kept only for a retention period),
//! and are deleted, with SQLite's secure delete, once their meeting started
//! more than [`TRANSCRIPT_KEEP_MS`] ago. An insert is one statement that
//! reads nothing, so an event line may be written under the `audio` lock
//! (DATA-10).
use protocol::audio::transcript::{
    MeetingLine, MeetingLineKind, STRIKE_WITHIN_MS, TRANSCRIPT_KEEP_MS, TRANSCRIPT_READ_BYTES,
    TRANSCRIPT_READ_LINES,
};
use rusqlite::{params, Connection, OptionalExtension, Row};

use crate::store::Store;

/// New table only: a database from before opens unchanged.
pub(crate) const SCHEMA: &str = r#"
    CREATE TABLE IF NOT EXISTS meeting_lines (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        room TEXT NOT NULL,
        started_at INTEGER NOT NULL,
        kind TEXT NOT NULL,
        principal TEXT,
        name TEXT,
        from_ms INTEGER NOT NULL,
        to_ms INTEGER NOT NULL,
        text TEXT NOT NULL DEFAULT '',
        named TEXT NOT NULL DEFAULT '',
        struck INTEGER NOT NULL DEFAULT 0
    );
    CREATE INDEX IF NOT EXISTS meeting_lines_by_meeting ON meeting_lines (room, started_at, id);
    CREATE INDEX IF NOT EXISTS meeting_lines_by_start ON meeting_lines (started_at);
"#;

/// The most lines one `seated` read goes through to find an agent's own.
const SEATED_SCAN: usize = TRANSCRIPT_READ_LINES * 4;

const COLUMNS: &str = "id, started_at, kind, principal, name, from_ms, to_ms, text, named, struck";

/// A line to write: everything but its id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NewLine {
    pub room: String,
    pub started_at: u64,
    pub kind: MeetingLineKind,
    pub principal: Option<String>,
    pub name: Option<String>,
    pub from: u64,
    pub to: u64,
    pub text: String,
    pub named: Vec<String>,
}

impl NewLine {
    /// The line as read back, under the id the store gave it.
    pub(crate) fn stored(self, id: u64) -> MeetingLine {
        MeetingLine {
            id,
            started_at: self.started_at,
            kind: self.kind,
            principal_id: self.principal,
            name: self.name,
            from: self.from,
            to: self.to,
            text: self.text,
            named: self.named,
            struck: false,
        }
    }
}

/// One page of a read: the lines, and whether more follow them.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct LinePage {
    pub lines: Vec<MeetingLine>,
    pub more: bool,
    /// The last line id the read went through, when it is past the last line
    /// it returns (lines it passed over were not the reader's): the reader's
    /// next cursor. `None`: the cursor is the last line returned.
    pub scanned: Option<u64>,
}

impl LinePage {
    /// Where the next read starts: past every line this one went through.
    pub(crate) fn cursor(&self, after: u64) -> u64 {
        self.scanned
            .or(self.lines.last().map(|line| line.id))
            .unwrap_or(after)
    }
}

/// What a strike found.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Strike {
    Struck(MeetingLine),
    /// No such line of that meeting.
    Missing,
    /// Not the striker's own `said` line, or older than a day.
    Refused,
}

fn no_database() -> rusqlite::Error {
    rusqlite::Error::InvalidParameterName("a transcript needs a database".into())
}

fn line_from_row(row: &Row<'_>) -> rusqlite::Result<MeetingLine> {
    let kind: String = row.get(2)?;
    let named: String = row.get(8)?;
    Ok(MeetingLine {
        id: row.get::<_, i64>(0)? as u64,
        started_at: row.get::<_, i64>(1)? as u64,
        kind: MeetingLineKind::parse(&kind).unwrap_or(MeetingLineKind::Gap),
        principal_id: row.get(3)?,
        name: row.get(4)?,
        from: row.get::<_, i64>(5)? as u64,
        to: row.get::<_, i64>(6)? as u64,
        text: row.get(7)?,
        named: named
            .split(',')
            .filter(|name| !name.is_empty())
            .map(str::to_string)
            .collect(),
        struck: row.get::<_, i64>(9)? != 0,
    })
}

/// Lines in order until [`TRANSCRIPT_READ_BYTES`] of text or `limit` lines;
/// `more` when some were left. The first line always fits.
fn page(lines: Vec<MeetingLine>, limit: usize) -> LinePage {
    let mut out = LinePage::default();
    let mut bytes = 0;
    for line in lines {
        if out.lines.len() >= limit
            || (!out.lines.is_empty() && bytes + line.text.len() > TRANSCRIPT_READ_BYTES)
        {
            out.more = true;
            break;
        }
        bytes += line.text.len();
        out.lines.push(line);
    }
    out
}

fn read_lines(
    c: &Connection,
    sql: &str,
    params: impl rusqlite::Params,
) -> rusqlite::Result<Vec<MeetingLine>> {
    let mut statement = c.prepare_cached(sql)?;
    let rows = statement.query_map(params, line_from_row)?;
    rows.collect()
}

/// One stretch an agent sat in a meeting: from its `agent_in` line to its
/// `agent_out` line, or on while it is still in.
struct Stretch {
    meeting: u64,
    /// The time and the id of the line that opened it.
    from: (u64, u64),
    /// Those of the line that closed it.
    to: (u64, u64),
}

impl Stretch {
    /// Was `line` said in it? By the time it was said; in the very
    /// millisecond of an end, by which line was written first.
    fn holds(&self, line: &MeetingLine) -> bool {
        let at = (line.from, line.id);
        self.meeting == line.started_at && at > self.from && at < self.to
    }
}

/// The stretches an agent sat in each meeting, from its `agent_in` and
/// `agent_out` lines; one still open runs on.
fn stretches(c: &Connection, room: &str, principal: &str) -> rusqlite::Result<Vec<Stretch>> {
    let events = read_lines(
        c,
        &format!(
            "SELECT {COLUMNS} FROM meeting_lines WHERE room = ?1 AND principal = ?2 \
             AND kind IN ('agent_in', 'agent_out') ORDER BY id"
        ),
        params![room, principal],
    )?;
    const OPEN: (u64, u64) = (u64::MAX, u64::MAX);
    let mut out = Vec::new();
    let mut open: Option<(u64, (u64, u64))> = None;
    for line in events {
        let at = (line.from, line.id);
        let ended = open.take();
        let close = |to| ended.map(|(meeting, from)| Stretch { meeting, from, to });
        match line.kind {
            MeetingLineKind::AgentIn => {
                out.extend(close(OPEN));
                open = Some((line.started_at, at));
            }
            _ => out.extend(close(at)),
        }
    }
    out.extend(open.map(|(meeting, from)| Stretch {
        meeting,
        from,
        to: OPEN,
    }));
    Ok(out)
}

impl Store {
    /// Write one line; the line as stored. A single INSERT that reads
    /// nothing (DATA-10 lets it run under the `audio` lock).
    pub(crate) fn insert_meeting_line(&self, line: NewLine) -> rusqlite::Result<MeetingLine> {
        let Some(c) = self.conn() else {
            return Err(no_database());
        };
        let written = c.execute(
            "INSERT INTO meeting_lines (room, started_at, kind, principal, name, from_ms, to_ms, text, named) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                line.room,
                line.started_at as i64,
                line.kind.as_str(),
                line.principal,
                line.name,
                line.from as i64,
                line.to as i64,
                line.text,
                line.named.join(","),
            ],
        );
        #[cfg(test)]
        let written = crate::sync::fault::reported(written);
        written?;
        let id = c.last_insert_rowid() as u64;
        Ok(line.stored(id))
    }

    /// The meeting of `room` that started at `started_at` has a transcript.
    pub(crate) fn meeting_has_lines(&self, room: &str, started_at: u64) -> rusqlite::Result<bool> {
        let Some(c) = self.conn() else {
            return Ok(false);
        };
        c.query_row(
            "SELECT EXISTS(SELECT 1 FROM meeting_lines WHERE room = ?1 AND started_at = ?2)",
            params![room, started_at as i64],
            |row| row.get(0),
        )
    }

    /// The lines of `room` after the cursor `after` (a line id), in order:
    /// of one meeting (`meeting`, its `started_at`), or of every one.
    pub(crate) fn meeting_lines_of(
        &self,
        room: &str,
        meeting: Option<u64>,
        after: u64,
        limit: usize,
    ) -> rusqlite::Result<LinePage> {
        let Some(c) = self.conn() else {
            return Ok(LinePage::default());
        };
        let limit = limit.clamp(1, TRANSCRIPT_READ_LINES);
        let lines = read_lines(
            &c,
            &format!(
                "SELECT {COLUMNS} FROM meeting_lines WHERE room = ?1 \
                 AND (?2 IS NULL OR started_at = ?2) AND id > ?3 ORDER BY id LIMIT ?4"
            ),
            params![
                room,
                meeting.map(|at| at as i64),
                after as i64,
                (limit + 1) as i64
            ],
        )?;
        Ok(page(lines, limit))
    }

    /// What was said in `room` after the cursor `after` while `principal`
    /// (an agent) sat in its meetings: `said` and `gap` lines from each
    /// stretch between its `agent_in` and its `agent_out`, or on to the
    /// meeting's end. Empty for anyone never brought into one.
    pub(crate) fn meeting_lines_seated(
        &self,
        room: &str,
        principal: &str,
        after: u64,
    ) -> rusqlite::Result<LinePage> {
        let Some(c) = self.conn() else {
            return Ok(LinePage::default());
        };
        let stretches = stretches(&c, room, principal)?;
        if stretches.is_empty() {
            return Ok(LinePage::default());
        }
        let lines = read_lines(
            &c,
            &format!(
                "SELECT {COLUMNS} FROM meeting_lines WHERE room = ?1 AND id > ?2 \
                 AND kind IN ('said', 'gap') ORDER BY id LIMIT ?3"
            ),
            params![room, after as i64, SEATED_SCAN as i64],
        )?;
        let scan_full = lines.len() == SEATED_SCAN;
        let last_scanned = lines.last().map(|line| line.id);
        let seated = lines
            .into_iter()
            .filter(|line| stretches.iter().any(|stretch| stretch.holds(line)))
            .collect();
        let mut page = page(seated, TRANSCRIPT_READ_LINES);
        // Every line of the scan was the reader's or passed over: the next
        // read starts after the scan, and more follow when it was full.
        if !page.more {
            page.scanned = last_scanned;
            page.more = scan_full;
        }
        Ok(page)
    }

    /// What was said in one meeting from `since` (Unix ms) up to the line
    /// `before_id`: the lines a named wake carries (2b), at most twenty.
    pub(crate) fn meeting_lines_before(
        &self,
        room: &str,
        started_at: u64,
        since: u64,
        before_id: u64,
    ) -> rusqlite::Result<Vec<MeetingLine>> {
        let Some(c) = self.conn() else {
            return Ok(Vec::new());
        };
        let mut lines = read_lines(
            &c,
            &format!(
                "SELECT {COLUMNS} FROM meeting_lines WHERE room = ?1 AND started_at = ?2 \
                 AND id < ?3 AND from_ms >= ?4 AND kind IN ('said', 'gap') ORDER BY id DESC LIMIT 20"
            ),
            params![room, started_at as i64, before_id as i64, since as i64],
        )?;
        lines.reverse();
        Ok(lines)
    }

    /// A speaker strikes their own `said` line within a day of saying it:
    /// its words are cleared (with secure delete) and it shows as struck.
    pub(crate) fn strike_meeting_line(
        &self,
        room: &str,
        id: u64,
        principal: &str,
        now: u64,
    ) -> rusqlite::Result<Strike> {
        let Some(mut c) = self.conn() else {
            return Err(no_database());
        };
        let found = c
            .query_row(
                &format!("SELECT {COLUMNS} FROM meeting_lines WHERE room = ?1 AND id = ?2"),
                params![room, id as i64],
                line_from_row,
            )
            .optional()?;
        let Some(mut line) = found else {
            return Ok(Strike::Missing);
        };
        let own =
            line.kind == MeetingLineKind::Said && line.principal_id.as_deref() == Some(principal);
        if !own || now.saturating_sub(line.to) > STRIKE_WITHIN_MS {
            return Ok(Strike::Refused);
        }
        crate::store::with_secure_delete(&mut c, |conn| {
            conn.execute(
                "UPDATE meeting_lines SET text = '', struck = 1 WHERE id = ?1",
                params![id as i64],
            )
        })?;
        line.text.clear();
        line.struck = true;
        Ok(Strike::Struck(line))
    }

    /// Delete the lines of every meeting that started more than
    /// [`TRANSCRIPT_KEEP_MS`] before `now`, with secure delete. How many.
    pub(crate) fn expire_meeting_lines(&self, now: u64) -> rusqlite::Result<usize> {
        let Some(mut c) = self.conn() else {
            return Ok(0);
        };
        let cutoff = now.saturating_sub(TRANSCRIPT_KEEP_MS) as i64;
        crate::store::with_secure_delete(&mut c, |conn| {
            conn.execute(
                "DELETE FROM meeting_lines WHERE started_at < ?1",
                params![cutoff],
            )
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(kind: MeetingLineKind, principal: &str, from: u64, text: &str) -> NewLine {
        NewLine {
            room: "desk".into(),
            started_at: 1_000,
            kind,
            principal: Some(principal.into()),
            name: Some(principal.trim_start_matches("pr_").into()),
            from,
            to: from + 500,
            text: text.into(),
            named: Vec::new(),
        }
    }

    fn store() -> (tempfile::TempDir, Store) {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path().join("text.db").to_str()).unwrap();
        (dir, store)
    }

    #[test]
    fn lines_come_back_in_order_after_the_cursor_and_by_meeting() {
        let (_dir, store) = store();
        let first = store
            .insert_meeting_line(line(MeetingLineKind::On, "pr_ali", 1_000, ""))
            .unwrap();
        store
            .insert_meeting_line(line(MeetingLineKind::Said, "pr_ali", 2_000, "merhaba"))
            .unwrap();
        let mut other = line(MeetingLineKind::Said, "pr_ali", 9_000, "başka");
        other.started_at = 8_000;
        store.insert_meeting_line(other).unwrap();
        let page = store.meeting_lines_of("desk", Some(1_000), 0, 50).unwrap();
        assert_eq!(page.lines.len(), 2);
        assert_eq!(page.lines[1].text, "merhaba");
        assert!(!page.more);
        let after = store
            .meeting_lines_of("desk", Some(1_000), first.id, 50)
            .unwrap();
        assert_eq!(after.lines.len(), 1);
        assert_eq!(
            store
                .meeting_lines_of("desk", None, 0, 50)
                .unwrap()
                .lines
                .len(),
            3,
            "every meeting of the loca"
        );
        assert!(store.meeting_has_lines("desk", 8_000).unwrap());
        assert!(!store.meeting_has_lines("desk", 7_000).unwrap());
        assert!(!store.meeting_has_lines("other", 1_000).unwrap());
    }

    #[test]
    fn a_read_stops_near_six_kilobytes_and_says_more() {
        let (_dir, store) = store();
        let words = "kelime ".repeat(200);
        for at in 0..20 {
            store
                .insert_meeting_line(line(MeetingLineKind::Said, "pr_ali", 2_000 + at, &words))
                .unwrap();
        }
        let page = store.meeting_lines_of("desk", Some(1_000), 0, 500).unwrap();
        let bytes: usize = page.lines.iter().map(|line| line.text.len()).sum();
        assert!(page.more);
        assert!(bytes <= TRANSCRIPT_READ_BYTES, "{bytes}");
        assert_eq!(page.lines.len(), TRANSCRIPT_READ_BYTES / words.len());
    }

    #[test]
    fn an_agent_reads_only_what_was_said_while_it_sat_in_the_meeting() {
        let (_dir, store) = store();
        let said = |from, text: &str| line(MeetingLineKind::Said, "pr_ali", from, text);
        store.insert_meeting_line(said(1_500, "before")).unwrap();
        store
            .insert_meeting_line(line(MeetingLineKind::AgentIn, "pr_bot", 2_000, ""))
            .unwrap();
        store.insert_meeting_line(said(2_500, "while")).unwrap();
        store
            .insert_meeting_line(line(MeetingLineKind::AgentOut, "pr_bot", 3_000, ""))
            .unwrap();
        store.insert_meeting_line(said(3_500, "after")).unwrap();
        store
            .insert_meeting_line(line(MeetingLineKind::AgentIn, "pr_bot", 4_000, ""))
            .unwrap();
        let last = store.insert_meeting_line(said(4_500, "again")).unwrap();
        let page = store.meeting_lines_seated("desk", "pr_bot", 0).unwrap();
        let texts: Vec<&str> = page.lines.iter().map(|line| line.text.as_str()).collect();
        assert_eq!(texts, ["while", "again"]);
        let page = store
            .meeting_lines_seated("desk", "pr_bot", last.id)
            .unwrap();
        assert!(page.lines.is_empty());
        assert!(store
            .meeting_lines_seated("desk", "pr_other", 0)
            .unwrap()
            .lines
            .is_empty());
    }

    /// Review 2a: thousands of lines said while the agent was out never stall
    /// its pull; the cursor passes over them and the lines after come.
    #[test]
    fn an_agents_pull_passes_over_lines_it_did_not_sit_in() {
        let (_dir, store) = store();
        let said = |from, text: &str| line(MeetingLineKind::Said, "pr_ali", from, text);
        let agent = |kind, from| line(kind, "pr_bot", from, "");
        store
            .insert_meeting_line(agent(MeetingLineKind::AgentIn, 1_000))
            .unwrap();
        store.insert_meeting_line(said(1_100, "first")).unwrap();
        store
            .insert_meeting_line(agent(MeetingLineKind::AgentOut, 1_200))
            .unwrap();
        for at in 0..(SEATED_SCAN as u64 + 100) {
            store.insert_meeting_line(said(2_000 + at, "away")).unwrap();
        }
        store
            .insert_meeting_line(agent(MeetingLineKind::AgentIn, 90_000))
            .unwrap();
        store.insert_meeting_line(said(90_100, "second")).unwrap();
        let (mut after, mut heard, mut reads) = (0, Vec::new(), 0);
        loop {
            let page = store.meeting_lines_seated("desk", "pr_bot", after).unwrap();
            heard.extend(page.lines.iter().map(|line| line.text.clone()));
            let next = page.cursor(after);
            assert!(
                next > after || !page.more,
                "a read that says more moves the cursor"
            );
            after = next;
            reads += 1;
            if !page.more || reads > 10 {
                break;
            }
        }
        assert_eq!(heard, ["first", "second"]);
        assert_eq!(
            store
                .meeting_lines_seated("desk", "pr_bot", after)
                .unwrap()
                .lines,
            Vec::new(),
            "nothing twice"
        );
    }

    #[test]
    fn only_the_speaker_strikes_their_own_line_within_a_day() {
        let (_dir, store) = store();
        let own = store
            .insert_meeting_line(line(MeetingLineKind::Said, "pr_ali", 2_000, "yanlış"))
            .unwrap();
        let event = store
            .insert_meeting_line(line(MeetingLineKind::On, "pr_ali", 2_100, ""))
            .unwrap();
        assert_eq!(
            store
                .strike_meeting_line("desk", own.id, "pr_deniz", 3_000)
                .unwrap(),
            Strike::Refused
        );
        assert_eq!(
            store
                .strike_meeting_line("desk", event.id, "pr_ali", 3_000)
                .unwrap(),
            Strike::Refused
        );
        assert_eq!(
            store
                .strike_meeting_line("desk", own.id, "pr_ali", own.to + STRIKE_WITHIN_MS + 1)
                .unwrap(),
            Strike::Refused
        );
        assert_eq!(
            store
                .strike_meeting_line("other", own.id, "pr_ali", 3_000)
                .unwrap(),
            Strike::Missing
        );
        let Strike::Struck(struck) = store
            .strike_meeting_line("desk", own.id, "pr_ali", 3_000)
            .unwrap()
        else {
            panic!("not struck");
        };
        assert!(struck.struck && struck.text.is_empty());
        let page = store.meeting_lines_of("desk", Some(1_000), 0, 50).unwrap();
        assert!(page.lines[0].struck && page.lines[0].text.is_empty());
    }

    #[test]
    fn lines_go_thirty_days_after_their_meeting_started() {
        let (_dir, store) = store();
        store
            .insert_meeting_line(line(MeetingLineKind::Said, "pr_ali", 2_000, "eski"))
            .unwrap();
        let mut fresh = line(MeetingLineKind::Said, "pr_ali", 2_000, "yeni");
        fresh.started_at = 1_000 + TRANSCRIPT_KEEP_MS;
        store.insert_meeting_line(fresh).unwrap();
        assert_eq!(
            store
                .expire_meeting_lines(1_000 + TRANSCRIPT_KEEP_MS)
                .unwrap(),
            0,
            "not before the thirtieth day ends"
        );
        assert_eq!(
            store
                .expire_meeting_lines(1_001 + TRANSCRIPT_KEEP_MS)
                .unwrap(),
            1
        );
        assert!(!store.meeting_has_lines("desk", 1_000).unwrap());
        assert!(store
            .meeting_has_lines("desk", 1_000 + TRANSCRIPT_KEEP_MS)
            .unwrap());
    }

    /// In the very millisecond an agent comes in or goes out, what was
    /// written before it came or after it left is not its to read.
    #[test]
    fn a_line_in_the_millisecond_of_a_stretchs_end_goes_by_the_order_written() {
        let (_dir, store) = store();
        let add = |kind, who: &str, text: &str| {
            store
                .insert_meeting_line(line(kind, who, 2_000, text))
                .unwrap()
        };
        add(MeetingLineKind::Said, "pr_ada", "before it came");
        add(MeetingLineKind::AgentIn, "pr_bot", "");
        add(MeetingLineKind::Said, "pr_ada", "while it sat");
        add(MeetingLineKind::AgentOut, "pr_bot", "");
        add(MeetingLineKind::Said, "pr_ada", "after it left");
        let page = store.meeting_lines_seated("desk", "pr_bot", 0).unwrap();
        let texts: Vec<&str> = page.lines.iter().map(|l| l.text.as_str()).collect();
        assert_eq!(texts, ["while it sat"]);
    }
}
