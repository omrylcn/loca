//! A rank's seats: in which locas a Master or Smaster sits at the table and
//! in which they watch from the door. Read and saved by the rank alone, and
//! only for the locas its door opens to (`reach`, the decision `GET /rooms`
//! lists with): any other name is treated as one that names nothing. Before
//! any seat is kept, the locas the rank has written in are offered as seats,
//! since nobody writes from the door.
use crate::hub::Hub;
use crate::store::{SeatError, SEATS_MAX};

/// The longest loca id a seat names.
const ROOM_MAX: usize = 128;

#[derive(Debug, PartialEq, Eq)]
pub enum SeatSaveError {
    Invalid(String),
    TooMany,
    Storage,
}

impl Hub {
    /// May a seat name `room`: it is there, it is neither a direct message
    /// nor a person's own loca (the `bb-` space), and the caller's door opens to it.
    fn seat_names(&self, room: &str, reach: &impl Fn(&str) -> bool) -> bool {
        reach(room) && self.room_exists(room) && self.loca_policy(room).listed
    }

    /// `{"stored", "seats": [{"room", "seated"}]}`: the kept seats, or, when
    /// none is kept yet (`stored: false`), the locas written in, as seats.
    /// `None` when they could not be read, which is not "nothing kept".
    pub fn own_seats(
        &self,
        principal_id: &str,
        reach: impl Fn(&str) -> bool,
    ) -> Option<serde_json::Value> {
        let kept = self
            .store
            .principal_seats(principal_id)
            .inspect_err(|error| tracing::error!(%error, "seats could not be read"))
            .ok()?;
        let stored = !kept.is_empty();
        let seats = if stored {
            kept
        } else {
            self.store
                .rooms_written_in(principal_id, SEATS_MAX)
                .inspect_err(|error| tracing::error!(%error, "written-in locas could not be read"))
                .ok()?
                .into_iter()
                .map(|room| (room, true))
                .collect()
        };
        let seats: Vec<_> = seats
            .into_iter()
            .filter(|(room, _)| self.seat_names(room, &reach))
            .map(|(room, seated)| serde_json::json!({ "room": room, "seated": seated }))
            .collect();
        Some(serde_json::json!({ "stored": stored, "seats": seats }))
    }

    /// Keep `{"seats": [{"room", "seated"}]}` for this rank. A seat naming a
    /// loca it may not name (`seat_names`: no such loca, a direct message,
    /// or one its door does not open to) is left out without an error. A
    /// deleted loca keeps its sealed row, so a seat naming it is kept.
    pub fn save_seats(
        &self,
        principal_id: &str,
        body: &serde_json::Value,
        reach: impl Fn(&str) -> bool,
    ) -> Result<(), SeatSaveError> {
        let invalid = |why: &str| SeatSaveError::Invalid(why.to_string());
        let only_seats = body.as_object().is_some_and(|fields| fields.len() == 1);
        let Some(list) = body
            .get("seats")
            .and_then(|v| v.as_array())
            .filter(|_| only_seats)
        else {
            return Err(invalid(
                "the body is {\"seats\": [{room, seated}]} and nothing else",
            ));
        };
        if list.len() > SEATS_MAX {
            return Err(SeatSaveError::TooMany);
        }
        let mut seats = Vec::with_capacity(list.len());
        for seat in list {
            let room = seat.get("room").and_then(|v| v.as_str()).unwrap_or("");
            let Some(seated) = seat.get("seated").and_then(|v| v.as_bool()) else {
                return Err(invalid("each seat needs seated: true or false"));
            };
            if room.is_empty() || room.len() > ROOM_MAX {
                return Err(invalid("each seat needs a loca id of 1 to 128 bytes"));
            }
            if self.seat_names(room, &reach) {
                seats.push((room.to_string(), seated));
            }
        }
        self.store
            .set_principal_seats(principal_id, &seats, self.now())
            .map_err(|error| match error {
                SeatError::TooMany => SeatSaveError::TooMany,
                SeatError::Storage => SeatSaveError::Storage,
            })
    }
}
