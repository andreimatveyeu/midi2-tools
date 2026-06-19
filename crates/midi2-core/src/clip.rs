//! Reading and writing the MIDI 2.0 **MIDI Clip File** (`.midi2`, `SMF2CLIP`).
//!
//! The format (M2-116-U v1.0) is deliberately tiny: an 8-byte ASCII magic
//! `SMF2CLIP` followed by a flat stream of UMP packets stored as big-endian
//! 32-bit words. There is no chunking or per-track structure like SMF 1.0 — time
//! is carried inline by Delta Clockstamp utility messages, and the clip is
//! bracketed by Start-of-Clip / End-of-Clip UMP Stream messages.

use crate::ump::{word_count, Packet};
use midi2::prelude::*;
use midi2::{ump_stream, utility};

/// The 8-byte file magic that opens every MIDI Clip File.
pub const MAGIC: &[u8; 8] = b"SMF2CLIP";

/// Largest tick delta that fits in one Delta Clockstamp message (20-bit).
pub const MAX_DELTA_TICKS: u32 = 0x000F_FFFF;

/// Errors from parsing a `.midi2` clip file.
#[derive(Debug, thiserror::Error)]
pub enum ClipError {
    /// Fewer than 8 bytes — not enough for the `SMF2CLIP` magic.
    #[error("file is too short to contain the 8-byte SMF2CLIP header")]
    TooShort,
    /// The first 8 bytes are not the ASCII magic `SMF2CLIP`.
    #[error("not a MIDI Clip File: expected magic \"SMF2CLIP\", found {0:?}")]
    BadMagic(String),
    /// A packet's declared word count runs past the end of the file.
    #[error("truncated UMP packet at byte offset {offset}: need {needed} words but only {available} remain")]
    Truncated {
        /// Byte offset of the truncated packet within the file.
        offset: usize,
        /// Number of 32-bit words the packet's message type requires.
        needed: usize,
        /// Number of words actually remaining in the stream.
        available: usize,
    },
    /// The clip body is not a whole number of 32-bit words.
    #[error("clip body length {0} is not a whole number of 32-bit words")]
    Misaligned(usize),
}

/// Parse a clip file's bytes into its UMP packet stream.
///
/// Validates the magic and that each packet is fully present; the packet
/// payloads themselves are not interpreted here — decode them with the `midi2`
/// crate's `UmpMessage::try_from`.
pub fn read_clip(data: &[u8]) -> Result<Vec<Packet>, ClipError> {
    if data.len() < 8 {
        return Err(ClipError::TooShort);
    }
    if &data[..8] != MAGIC {
        let shown: String = data[..8].iter().map(|&b| b as char).collect();
        return Err(ClipError::BadMagic(shown));
    }
    let body = &data[8..];
    if !body.len().is_multiple_of(4) {
        return Err(ClipError::Misaligned(body.len()));
    }

    // Read all words up front; we index into them by word position.
    let words: Vec<u32> = body
        .chunks_exact(4)
        .map(|c| u32::from_be_bytes([c[0], c[1], c[2], c[3]]))
        .collect();

    let mut packets = Vec::new();
    let mut i = 0;
    while i < words.len() {
        let mt = (words[i] >> 28) as u8;
        let n = word_count(mt);
        if i + n > words.len() {
            return Err(ClipError::Truncated {
                offset: 8 + i * 4,
                needed: n,
                available: words.len() - i,
            });
        }
        packets.push(Packet::new(&words[i..i + n]));
        i += n;
    }
    Ok(packets)
}

/// Serialise a packet stream into clip-file bytes (magic + big-endian words).
pub fn write_clip(packets: &[Packet]) -> Vec<u8> {
    let mut out = Vec::with_capacity(8 + packets.iter().map(|p| p.len() * 4).sum::<usize>());
    out.extend_from_slice(MAGIC);
    for p in packets {
        for &w in p.words() {
            out.extend_from_slice(&w.to_be_bytes());
        }
    }
    out
}

// --- Builders for the structural / timing packets a clip needs ----------------
//
// These wrap the `midi2` crate's typed UMP Stream / Utility messages; we only
// copy the encoded words into our framing [`Packet`].

/// UMP Stream "Start of Clip" message.
pub fn start_of_clip() -> Packet {
    Packet::new(ump_stream::StartOfClip::<[u32; 4]>::new().data())
}

/// UMP Stream "End of Clip" message.
pub fn end_of_clip() -> Packet {
    Packet::new(ump_stream::EndOfClip::<[u32; 4]>::new().data())
}

/// Utility "Delta Clockstamp Ticks Per Quarter Note".
pub fn dctpq(ticks_per_quarter: u16) -> Packet {
    let mut m = utility::DeltaClockstampTpq::<[u32; 4]>::new();
    m.set_time_data(ticks_per_quarter);
    Packet::new(m.data())
}

/// Utility "Delta Clockstamp" for a 20-bit tick delta.
///
/// Panics if `ticks > MAX_DELTA_TICKS`; use [`delta_clockstamps`] for arbitrary deltas.
pub fn delta_clockstamp(ticks: u32) -> Packet {
    assert!(
        ticks <= MAX_DELTA_TICKS,
        "delta {ticks} exceeds 20-bit range"
    );
    let mut m = utility::DeltaClockstamp::<[u32; 4]>::new();
    m.set_time_data(u20::new(ticks));
    Packet::new(m.data())
}

/// Emit one or more Delta Clockstamp packets summing to `ticks`, splitting deltas
/// larger than the 20-bit field across multiple messages.
pub fn delta_clockstamps(mut ticks: u32) -> Vec<Packet> {
    if ticks == 0 {
        return Vec::new();
    }
    let mut out = Vec::new();
    while ticks > MAX_DELTA_TICKS {
        out.push(delta_clockstamp(MAX_DELTA_TICKS));
        ticks -= MAX_DELTA_TICKS;
    }
    out.push(delta_clockstamp(ticks));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_read_write() {
        let packets = vec![
            start_of_clip(),
            dctpq(480),
            delta_clockstamp(480),
            end_of_clip(),
        ];
        let bytes = write_clip(&packets);
        assert_eq!(&bytes[..8], MAGIC);
        let back = read_clip(&bytes).unwrap();
        assert_eq!(back, packets);
    }

    #[test]
    fn rejects_bad_magic() {
        let mut bytes = b"NOTACLIP".to_vec();
        bytes.extend_from_slice(&[0; 4]);
        assert!(matches!(read_clip(&bytes), Err(ClipError::BadMagic(_))));
    }

    #[test]
    fn detects_truncated_packet() {
        // A MIDI 2.0 CV message claims 2 words but only 1 is present.
        let mut bytes = MAGIC.to_vec();
        bytes.extend_from_slice(&0x4091_3C00u32.to_be_bytes());
        assert!(matches!(
            read_clip(&bytes),
            Err(ClipError::Truncated { .. })
        ));
    }

    #[test]
    fn splits_large_delta() {
        let parts = delta_clockstamps(MAX_DELTA_TICKS + 10);
        assert_eq!(parts.len(), 2);
    }
}
