//! The meeting's one shared screen: who shares, what ends it, and what media is told of it.
//!
//! A seat shares by its own person's word only, one at a time, and media
//! forwards the video of no other seat. The book keeps the sharer's seat
//! number, in memory: it goes with the seat, with another page taking the
//! seat over, and with a media process that cannot carry a screen. A page
//! that was away hears on its return what it missed: who stopped its
//! screen, and whether the picture it is sent stands still.
use protocol::audio::AudioServerFrame;
use protocol::media::{CallId, ToMedia};

use super::{Book, Meeting, Outcome, Refusal, Seat, SocketId};

/// A seat's part in the shared screen.
#[derive(Debug, Clone, Default)]
pub(super) struct Side {
    /// Its page takes a shared screen, as its join said.
    pub(super) takes: bool,
    /// Who stopped its screen since it last shared. Told again on every
    /// return: the first word can go to a socket that is already dead, and
    /// a page that never heard it asks for its share again.
    pub(super) stopped_by: Option<String>,
    /// Media's word on this connection: the picture it is sent stands still
    /// for want of room on its path. `None` until media has said either.
    pub(super) paused: Option<bool>,
}

impl Side {
    pub(super) fn of(takes: bool) -> Self {
        Self {
            takes,
            ..Self::default()
        }
    }

    /// What its page hears before it is told its seat, so it lets a stopped
    /// screen go before it asks for its share again.
    pub(super) fn missed_stop(&self, room: &str) -> Option<AudioServerFrame> {
        let by = self.stopped_by.clone()?;
        Some(AudioServerFrame::MeetingScreenStopped {
            room: room.to_string(),
            by,
        })
    }

    /// And after it: how its picture stands.
    pub(super) fn missed_pause(&self, room: &str) -> Option<AudioServerFrame> {
        let paused = self.paused?;
        Some(AudioServerFrame::MeetingScreenPaused {
            room: room.to_string(),
            paused,
        })
    }
}

/// What asks media to make a seat's connection: its offer has the video
/// lines when the page takes them and media can carry them (`screens`).
/// The sharer is named again after its own seat: media may have let the
/// name go with the seat.
pub(super) fn admit(
    call: &CallId,
    seat: &Seat,
    sharer: Option<u8>,
    screens: bool,
    out: &mut Outcome,
) {
    out.media(ToMedia::Admit {
        call: call.clone(),
        seat: seat.seat,
        muted: seat.muted,
        screen: screens && seat.screen.takes,
    });
    if sharer == Some(seat.seat) {
        out.media(ToMedia::Screen {
            call: call.clone(),
            seat: sharer,
        });
    }
}

impl Meeting {
    /// The person whose screen everyone sees.
    pub(super) fn sharer(&self) -> Option<&Seat> {
        let index = self.by_number(self.sharer?)?;
        self.seats.get(index)
    }

    /// The screen ends if it is `seat`'s. True when it was.
    pub(super) fn unshare(&mut self, seat: u8, out: &mut Outcome) -> bool {
        if self.sharer != Some(seat) {
            return false;
        }
        self.sharer = None;
        out.media(ToMedia::Screen {
            call: self.call.clone(),
            seat: None,
        });
        true
    }
}

impl Book {
    /// Start or stop sharing one's own screen. The first of two who press
    /// at once has it; the other is refused `sharing`. An agent's view gives
    /// way to it (`stage.rs`).
    pub(crate) fn share(
        &mut self,
        socket: SocketId,
        room: &str,
        on: bool,
    ) -> Result<Outcome, Refusal> {
        let screens = self.screens;
        let meeting = self.meetings.get_mut(room).ok_or(Refusal::NotSeated)?;
        let index = meeting.socket_seat(socket).ok_or(Refusal::NotSeated)?;
        let (number, takes) = (meeting.seats[index].seat, meeting.seats[index].screen.takes);
        let mut out = Outcome::default();
        if !on {
            if meeting.unshare(number, &mut out) {
                self.roster(room, &mut out);
            }
            return Ok(out);
        }
        match meeting.sharer {
            Some(sharer) if sharer != number => return Err(Refusal::Sharing),
            _ if !screens || !takes => return Err(Refusal::Unavailable),
            Some(_) => {}
            None => {
                let by = meeting.seats[index].name.clone();
                meeting.clear_stage(room, Some(&by), &mut out);
                meeting.sharer = Some(number);
                meeting.seats[index].screen.stopped_by = None;
                out.media(ToMedia::Screen {
                    call: meeting.call.clone(),
                    seat: Some(number),
                });
                self.roster(room, &mut out);
            }
        }
        Ok(out)
    }

    /// Stop someone's screen on behalf of `by` (a name): they are told who
    /// did it, now or when their page is back. Someone who does not share is
    /// left as they are. `None` when they are not seated.
    pub(crate) fn stop_screen(&mut self, room: &str, principal: &str, by: &str) -> Option<Outcome> {
        let meeting = self.meetings.get_mut(room)?;
        let index = meeting.position(principal)?;
        let (number, socket) = (meeting.seats[index].seat, meeting.seats[index].socket());
        let mut out = Outcome::default();
        if meeting.unshare(number, &mut out) {
            let screen = &mut meeting.seats[index].screen;
            screen.stopped_by = Some(by.to_string());
            if let Some((socket, stopped)) = socket.zip(screen.missed_stop(room)) {
                out.send(socket, stopped);
            }
            self.roster(room, &mut out);
        }
        Some(out)
    }

    /// Media's word that the screen `seat` is sent stands still for want of
    /// room on its path, or moves again: for that person's page alone, on its
    /// return when it is away or not yet back after this server started.
    pub(crate) fn screen_paused(&mut self, call: &CallId, seat: u8, paused: bool) -> Outcome {
        let mut out = Outcome::default();
        let Some((room, meeting)) = self.meeting_of(call) else {
            return out;
        };
        let Some(index) = meeting.by_number(seat) else {
            if let Some(ghost) = meeting.ghosts.get_mut(&seat) {
                ghost.paused = Some(paused);
            }
            return out;
        };
        let target = &mut meeting.seats[index];
        target.screen.paused = Some(paused);
        if let Some((socket, frame)) = target.socket().zip(target.screen.missed_pause(&room)) {
            out.send(socket, frame);
        }
        out
    }
}
