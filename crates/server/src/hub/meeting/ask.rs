//! What a Meeting frame needs from outside the book, read before the `audio` lock: the sender, their rights, whom they act on.
//!
//! MEET-5: no store read happens under the `audio` lock in Meeting. A frame
//! is answered in two steps: [`Hub::meeting_ask`] copies what the book says
//! (the lock held only for the copy) and reads people and rights without
//! the lock; `meeting_frame` then takes the lock, and before it applies
//! asks again everything that needs no store (review 4, S2): the socket
//! still exists, its session is still in memory, the actor is still the
//! loca's Operator or a rank, the joiner is not banned or muted since, a
//! target's rank has not risen in memory (the Smaster registry), and the
//! meeting acted on is the one read. An act whose re-check of a right fails
//! is refused `forbidden`; one whose meeting is gone meanwhile `not_seated`. A rank changed only in the store is seen at the
//! next frame. Every read is three-state (`hub/audio/read.rs`): an unread
//! answers `unavailable` and changes nothing.
use std::collections::HashMap;

use protocol::audio::AudioClientFrame;

use super::super::super::{
    secret_hash, BuildingRole, Hub, RecoverMutex, RequestAuthority, SessionIdentity,
};
use super::super::AudioBook;
use super::super::{yes, Read};
use super::eligibility::{Person, Place};
use super::types::Refusal;

/// What one frame's sender was read as, without the lock.
pub(crate) struct Asked {
    /// The session the socket had when it was read; the frame is dropped if
    /// the socket has another by the time the lock is taken.
    pub(super) token: String,
    pub(super) reads: Reads,
    /// The call of the loca's meeting when read: an act lands only on it.
    pub(super) call: Option<protocol::media::CallId>,
    /// What the store says of an agent being brought in (`meeting_agent`)
    /// or given the stage (`meeting_stage_give`).
    pub(super) agent: Option<Read<super::agents::AgentRead>>,
}

/// The reads a frame needs: none for one about the sender's own seat.
pub(super) enum Reads {
    None,
    Join(Read<Joiner>),
    Act {
        actor: Read<Standing>,
        /// The Building rank of each person the act may reach, by
        /// principal (`None`: no rank, or no such person).
        ranks: HashMap<String, Read<Option<BuildingRole>>>,
    },
}

/// A joiner as the loca's rules read them, the part that depends on the
/// book (a return needs no loca seat and passes the extension off) left to
/// the locked step.
pub(super) struct Joiner {
    pub(super) person: Person,
    /// The name the session shows (a ban or mute is under a name).
    pub(super) shown: String,
    /// Not bound to another loca, let in by the door, neither muted nor
    /// banned there.
    pub(super) rights: bool,
    /// Holds a seat in the loca.
    pub(super) loca_seat: bool,
    pub(super) place: Place,
}

/// Someone acting on others in a meeting, as their session shows them.
pub(super) struct Standing {
    pub(super) name: String,
    pub(super) session: SessionIdentity,
    pub(super) authority: RequestAuthority,
    /// The loca's Operator, the Master or a Smaster, were they present.
    pub(super) operator: bool,
    /// Holds a seat in the loca (present without a meeting seat).
    pub(super) loca_seat: bool,
}

impl Hub {
    /// A Meeting frame: its reads of people and rights first, without the
    /// lock, then the lock and the book (MEET-5).
    pub(crate) fn meeting_frame_read_first(&self, socket: u64, frame: AudioClientFrame) {
        if frame.calls_a_person() {
            return self.meeting_call_frame(socket, frame);
        }
        let Some(asked) = self.meeting_ask(socket, &frame) else {
            return;
        };
        #[cfg(test)]
        let hook = self.audio_lock().meeting.ask_hook.clone();
        #[cfg(test)]
        if let Some(hook) = hook {
            hook();
        }
        let mut audio = self.audio_lock();
        self.meeting_frame(&mut audio, socket, frame, asked);
    }

    /// Read what `frame` needs, the lock taken only to copy the socket's
    /// session and the people the act may reach. `None`: no such socket.
    pub(crate) fn meeting_ask(&self, socket: u64, frame: &AudioClientFrame) -> Option<Asked> {
        let room = frame.meeting_room()?.to_string();
        let (token, principal, seated, call) = {
            let audio = self.audio_lock();
            let endpoint = audio.sockets.get(&socket)?;
            let call = audio
                .meeting
                .book
                .meetings
                .get(&room)
                .map(|m| m.call.clone());
            let seated: Vec<String> = match frame {
                AudioClientFrame::MeetingMuteAll { .. } => audio
                    .meeting
                    .book
                    .participants()
                    .into_iter()
                    .filter(|seat| seat.room == room)
                    .map(|seat| seat.principal)
                    .collect(),
                _ => Vec::new(),
            };
            (
                endpoint.session.clone(),
                endpoint.principal.clone(),
                seated,
                call,
            )
        };
        let reads = match frame {
            AudioClientFrame::MeetingJoin { .. } => {
                Reads::Join(self.meeting_joiner_read(&room, &token))
            }
            AudioClientFrame::MeetingEnd { .. } => Reads::Act {
                actor: self.meeting_actor_read(&room, &token, &principal),
                ranks: HashMap::new(),
            },
            AudioClientFrame::MeetingMuteAll { .. } => Reads::Act {
                actor: self.meeting_actor_read(&room, &token, &principal),
                ranks: self.meeting_ranks(seated),
            },
            AudioClientFrame::MeetingHandLower { .. } => Reads::Act {
                actor: self.meeting_actor_read(&room, &token, &principal),
                ranks: HashMap::new(),
            },
            AudioClientFrame::MeetingMutePerson {
                principal: target, ..
            }
            | AudioClientFrame::MeetingScreenStop {
                principal: target, ..
            }
            | AudioClientFrame::MeetingEvict {
                principal: target, ..
            } => Reads::Act {
                actor: self.meeting_actor_read(&room, &token, &principal),
                ranks: self.meeting_ranks(vec![target.clone()]),
            },
            _ => Reads::None,
        };
        let agent = match frame {
            AudioClientFrame::MeetingAgent {
                agent,
                seated: true,
                ..
            } => Some(self.meeting_agent_read(agent)),
            AudioClientFrame::MeetingStageGive { agent, .. } => {
                Some(self.stage_agent_read(&room, agent))
            }
            _ => None,
        };
        Some(Asked {
            token,
            reads,
            call,
            agent,
        })
    }

    /// Under the lock, before a frame applies: what was read and may have
    /// changed in memory since, asked again (review 4, S2). `Err` refuses
    /// the frame; an act's standing and a target's rank are brought up to
    /// date in place.
    pub(super) fn meeting_recheck(
        &self,
        audio: &AudioBook,
        room: &str,
        asked: &mut Asked,
    ) -> Result<(), Refusal> {
        if matches!(asked.reads, Reads::None) {
            return Ok(());
        }
        if !self
            .sessions
            .lock_or_recover()
            .contains_key(&secret_hash(&asked.token))
        {
            return Err(Refusal::Forbidden);
        }
        let now = audio.meeting.book.meetings.get(room).map(|m| &m.call);
        match &mut asked.reads {
            Reads::None => Ok(()),
            Reads::Join(read) => {
                if let Read::Yes(joiner) = read {
                    joiner.rights &= !self.kept_out_of_meeting(room, &joiner.shown)
                        && !self.kept_out_of_meeting(room, &joiner.person.name);
                }
                Ok(())
            }
            Reads::Act { actor, ranks } => {
                // The meeting read is not the one running now: not a right
                // refused, the meeting is gone (review 5, nit 3).
                if now != asked.call.as_ref() {
                    return Err(Refusal::NotSeated);
                }
                if let Read::Yes(standing) = actor {
                    standing.operator = standing.operator
                        && self.loca_operator_by(
                            room,
                            &standing.authority,
                            || Some(standing.session.clone()),
                            &standing.session.name,
                        );
                }
                let smasters: Vec<String> = self
                    .smasters
                    .lock_or_recover()
                    .values()
                    .map(|record| record.name.clone())
                    .collect();
                for seat in audio.meeting.book.participants() {
                    if !smasters.contains(&seat.name) {
                        continue;
                    }
                    if let Some(Read::Yes(rank)) = ranks.get_mut(&seat.principal) {
                        if !matches!(rank, Some(BuildingRole::Master)) {
                            *rank = Some(BuildingRole::Smaster);
                        }
                    }
                }
                Ok(())
            }
        }
    }

    /// The joiner's person and the loca's rules for them, without the book.
    fn meeting_joiner_read(&self, room: &str, token: &str) -> Read<Joiner> {
        let place = self.meeting_place(room);
        let (session, principal) = yes!(self.audio_human(token));
        let rights = yes!(self.meeting_rights(room, &session, &principal));
        Read::Yes(Joiner {
            shown: session.name.clone(),
            rights,
            loca_seat: self.holds_loca_seat(room, &principal.id),
            place,
            person: Person {
                rank: self.meeting_rank(room, &session, &principal),
                principal: principal.id,
                name: principal.display_name,
                expires_at: session.expires_at,
            },
        })
    }

    /// The actor's standing in this loca: no session or no human is a no.
    fn meeting_actor_read(&self, room: &str, token: &str, principal: &str) -> Read<Standing> {
        let (session, person) = yes!(self.audio_human(token));
        let authority = Hub::authority_of(&session, &person);
        Read::Yes(Standing {
            operator: self.loca_operator_by(
                room,
                &authority,
                || Some(session.clone()),
                &session.name,
            ),
            loca_seat: self.holds_loca_seat(room, principal),
            name: person.display_name,
            authority,
            session,
        })
    }

    /// The Building rank of each of `people`, read three-state.
    fn meeting_ranks(&self, people: Vec<String>) -> HashMap<String, Read<Option<BuildingRole>>> {
        people
            .into_iter()
            .map(|principal| {
                let rank = match Read::of(
                    "a person acted on",
                    self.store.active_principal_read(&principal),
                ) {
                    Read::Yes(person) => Read::Yes(Some(person.role)),
                    Read::No => Read::Yes(None),
                    Read::Unread(why) => Read::Unread(why),
                };
                (principal, rank)
            })
            .collect()
    }
}

impl Joiner {
    /// What the join may be, now that the book has said whether it is a
    /// return (`listed`: seated there already, or a proven held seat). A
    /// newcomer needs a seat in the loca and the extension on; a return
    /// needs neither (turning the extension off refuses new joins and ends
    /// no meeting); everyone needs their rights. An unread is `unavailable`:
    /// the page tries again, and nothing it holds is released.
    pub(super) fn verdict(read: Read<Joiner>, room: &str, listed: bool) -> Result<Person, Refusal> {
        let joiner = match read {
            Read::Yes(joiner) => joiner,
            Read::No => return Err(Refusal::Forbidden),
            Read::Unread(why) => {
                tracing::warn!(room, %why, "a meeting join waits: the store could not answer");
                return Err(Refusal::Unavailable);
            }
        };
        if !joiner.rights || !(joiner.loca_seat || listed) || joiner.place == Place::Never {
            return Err(Refusal::Forbidden);
        }
        if joiner.place == Place::Off && !listed {
            return Err(Refusal::Off);
        }
        Ok(joiner.person)
    }
}
