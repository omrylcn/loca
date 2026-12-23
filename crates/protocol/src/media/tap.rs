//! The tap socket between loca-media and loca-scribe: binary frames carrying copies of a tapped call's packets.
//!
//! Media listens on `tap.sock` and takes one reader at a time; it writes, the reader never does. A
//! connection opens with media's `hello`. Every frame is a 4-byte big-endian length (of everything after
//! it), one kind byte, then the body. Integers are big-endian; a call id is one length byte and its bytes.
//!
//! ```text
//! hello  1  proto:u32 media_boot:u64
//! packet 2  call seat:u8 n:u32 seq:u64 ts:u32 at_ms:u64 payload (the rest)
//! gone   3  call seat:u8
//! closed 4  call
//! ```
//!
//! A `packet` is an Opus payload exactly as the seat sent it, after media's mute and ingress checks: `n`
//! is the seat's admit number (a new occupant has a new one), `seq` the extended RTP sequence number, `ts`
//! the RTP timestamp (48 kHz units) and `at_ms` when media took it, in Unix milliseconds. `gone` says
//! the seat's occupant left (frames keep their order, so it comes before any packet of a next one); `closed` says no more packets of the call come (it closed, or its tap
//! went off). Like the control channel, nothing here names a loca or a person.
use super::{CallId, MAX_CALL_ID_BYTES};

/// The newest tap version this build speaks. The reader closes a connection whose `hello` names a
/// version it does not speak.
pub const TAP_PROTO: u32 = 1;
/// The largest frame either side accepts: a packet's header and the largest payload media forwards
/// (1,500 bytes), with room.
pub const MAX_TAP_FRAME_BYTES: usize = 4096;

const HELLO: u8 = 1;
const PACKET: u8 = 2;
const GONE: u8 = 3;
const CLOSED: u8 = 4;

/// One copied packet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TapPacket {
    pub call: CallId,
    pub seat: u8,
    pub n: u32,
    pub seq: u64,
    pub ts: u32,
    pub at_ms: u64,
    pub payload: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TapFrame {
    Hello { proto: u32, media_boot: u64 },
    Packet(TapPacket),
    Gone { call: CallId, seat: u8 },
    Closed { call: CallId },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TapError {
    TooLong(usize),
    /// The frame is cut short, names an unknown kind, or carries a call id that cannot be one.
    Malformed(&'static str),
}

impl std::fmt::Display for TapError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            TapError::TooLong(n) => {
                write!(f, "tap frame of {n} bytes is over {MAX_TAP_FRAME_BYTES}")
            }
            TapError::Malformed(why) => write!(f, "tap frame is malformed: {why}"),
        }
    }
}

impl std::error::Error for TapError {}

fn put_call(out: &mut Vec<u8>, call: &CallId) {
    // A call id is at most MAX_CALL_ID_BYTES (64), so its length fits one byte.
    out.push(call.0.len().min(MAX_CALL_ID_BYTES) as u8);
    out.extend_from_slice(&call.0.as_bytes()[..call.0.len().min(MAX_CALL_ID_BYTES)]);
}

impl TapFrame {
    /// The whole frame, length prefix included.
    pub fn encode(&self) -> Result<Vec<u8>, TapError> {
        let mut body = Vec::with_capacity(64);
        match self {
            TapFrame::Hello { proto, media_boot } => {
                body.push(HELLO);
                body.extend_from_slice(&proto.to_be_bytes());
                body.extend_from_slice(&media_boot.to_be_bytes());
            }
            TapFrame::Packet(p) => {
                body.reserve(p.payload.len() + 32);
                body.push(PACKET);
                put_call(&mut body, &p.call);
                body.push(p.seat);
                body.extend_from_slice(&p.n.to_be_bytes());
                body.extend_from_slice(&p.seq.to_be_bytes());
                body.extend_from_slice(&p.ts.to_be_bytes());
                body.extend_from_slice(&p.at_ms.to_be_bytes());
                body.extend_from_slice(&p.payload);
            }
            TapFrame::Gone { call, seat } => {
                body.push(GONE);
                put_call(&mut body, call);
                body.push(*seat);
            }
            TapFrame::Closed { call } => {
                body.push(CLOSED);
                put_call(&mut body, call);
            }
        }
        if body.len() > MAX_TAP_FRAME_BYTES {
            return Err(TapError::TooLong(body.len()));
        }
        let mut frame = Vec::with_capacity(body.len() + 4);
        frame.extend_from_slice(&(body.len() as u32).to_be_bytes());
        frame.extend_from_slice(&body);
        Ok(frame)
    }

    /// One frame's body (everything after the length prefix) read back.
    pub fn decode(body: &[u8]) -> Result<TapFrame, TapError> {
        if body.len() > MAX_TAP_FRAME_BYTES {
            return Err(TapError::TooLong(body.len()));
        }
        let mut r = Reader(body);
        let frame = match r.u8()? {
            HELLO => TapFrame::Hello {
                proto: r.u32()?,
                media_boot: r.u64()?,
            },
            PACKET => TapFrame::Packet(TapPacket {
                call: r.call()?,
                seat: r.u8()?,
                n: r.u32()?,
                seq: r.u64()?,
                ts: r.u32()?,
                at_ms: r.u64()?,
                payload: r.rest(),
            }),
            GONE => TapFrame::Gone {
                call: r.call()?,
                seat: r.u8()?,
            },
            CLOSED => TapFrame::Closed { call: r.call()? },
            _ => return Err(TapError::Malformed("unknown kind")),
        };
        if !r.0.is_empty() {
            return Err(TapError::Malformed("bytes after the frame"));
        }
        Ok(frame)
    }
}

/// The body length a frame header announces, refused above [`MAX_TAP_FRAME_BYTES`] or when empty.
pub fn tap_body_len(header: [u8; 4]) -> Result<usize, TapError> {
    let len = u32::from_be_bytes(header) as usize;
    if len > MAX_TAP_FRAME_BYTES {
        return Err(TapError::TooLong(len));
    }
    if len == 0 {
        return Err(TapError::Malformed("an empty frame"));
    }
    Ok(len)
}

struct Reader<'a>(&'a [u8]);

impl Reader<'_> {
    fn take<const N: usize>(&mut self) -> Result<[u8; N], TapError> {
        let (head, rest) = self
            .0
            .split_first_chunk::<N>()
            .ok_or(TapError::Malformed("cut short"))?;
        self.0 = rest;
        Ok(*head)
    }

    fn u8(&mut self) -> Result<u8, TapError> {
        Ok(self.take::<1>()?[0])
    }

    fn u32(&mut self) -> Result<u32, TapError> {
        Ok(u32::from_be_bytes(self.take()?))
    }

    fn u64(&mut self) -> Result<u64, TapError> {
        Ok(u64::from_be_bytes(self.take()?))
    }

    fn call(&mut self) -> Result<CallId, TapError> {
        let len = usize::from(self.u8()?);
        if len > self.0.len() {
            return Err(TapError::Malformed("cut short"));
        }
        let (id, rest) = self.0.split_at(len);
        self.0 = rest;
        let call = CallId(String::from_utf8_lossy(id).into_owned());
        if !call.is_valid() {
            return Err(TapError::Malformed("not a call id"));
        }
        Ok(call)
    }

    fn rest(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.0).to_vec()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call() -> CallId {
        CallId("c-7f3a".into())
    }

    fn round_trip(frame: &TapFrame) -> TapFrame {
        let bytes = frame.encode().expect("encode");
        let len = tap_body_len(bytes[..4].try_into().expect("header")).expect("length");
        assert_eq!(len, bytes.len() - 4);
        TapFrame::decode(&bytes[4..]).expect("decode")
    }

    #[test]
    fn every_tap_frame_survives_a_round_trip() {
        for frame in [
            TapFrame::Hello {
                proto: TAP_PROTO,
                media_boot: u64::MAX,
            },
            TapFrame::Packet(TapPacket {
                call: call(),
                seat: 12,
                n: 7,
                seq: (1 << 40) + 3,
                ts: u32::MAX,
                at_ms: 1_766_000_000_123,
                payload: vec![0xfc, 1, 2, 3],
            }),
            TapFrame::Packet(TapPacket {
                call: call(),
                seat: 1,
                n: 1,
                seq: 0,
                ts: 0,
                at_ms: 0,
                payload: Vec::new(),
            }),
            TapFrame::Gone {
                call: call(),
                seat: 3,
            },
            TapFrame::Closed { call: call() },
        ] {
            assert_eq!(round_trip(&frame), frame);
        }
    }

    #[test]
    fn the_packet_layout_is_the_documented_one() {
        let frame = TapFrame::Packet(TapPacket {
            call: CallId("ab".into()),
            seat: 2,
            n: 1,
            seq: 5,
            ts: 960,
            at_ms: 1,
            payload: vec![9],
        })
        .encode()
        .expect("encode");
        let expected: Vec<u8> = [
            &[0, 0, 0, 30][..],
            &[2, 2, b'a', b'b', 2],
            &[0, 0, 0, 1],
            &[0, 0, 0, 0, 0, 0, 0, 5],
            &[0, 0, 3, 192],
            &[0, 0, 0, 0, 0, 0, 0, 1],
            &[9],
        ]
        .concat();
        assert_eq!(frame, expected);
    }

    #[test]
    fn a_malformed_or_oversized_frame_is_refused() {
        let good = TapFrame::Gone {
            call: call(),
            seat: 3,
        }
        .encode()
        .expect("encode");
        let body = &good[4..];
        assert!(
            TapFrame::decode(&body[..body.len() - 1]).is_err(),
            "cut short"
        );
        assert!(
            TapFrame::decode(&[body, &[0]].concat()).is_err(),
            "trailing"
        );
        assert!(TapFrame::decode(&[9]).is_err(), "unknown kind");
        assert!(
            TapFrame::decode(&[CLOSED, 3, b'a', b' ', b'b']).is_err(),
            "not a call id"
        );
        assert!(TapFrame::decode(&[CLOSED, 0]).is_err(), "empty call id");
        assert_eq!(
            tap_body_len(((MAX_TAP_FRAME_BYTES + 1) as u32).to_be_bytes()),
            Err(TapError::TooLong(MAX_TAP_FRAME_BYTES + 1))
        );
        assert!(tap_body_len([0; 4]).is_err());
        let huge = TapFrame::Packet(TapPacket {
            call: call(),
            seat: 1,
            n: 1,
            seq: 1,
            ts: 1,
            at_ms: 1,
            payload: vec![0; MAX_TAP_FRAME_BYTES],
        });
        assert!(matches!(huge.encode(), Err(TapError::TooLong(_))));
    }
}
