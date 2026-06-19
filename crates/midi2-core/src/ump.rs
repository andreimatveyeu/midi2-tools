//! Raw Universal MIDI Packet (UMP) word handling.
//!
//! A UMP packet is 1, 2, 3 or 4 big-endian 32-bit words. The number of words is
//! determined solely by the Message Type nibble (the top 4 bits of word 0), so a
//! reader can always advance through a stream without understanding the payload.

/// A single UMP packet: 1–4 32-bit words, in order.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Packet {
    words: [u32; 4],
    len: u8,
}

impl Packet {
    /// Build a packet from its words. Panics if `words` is empty or > 4 long.
    pub fn new(words: &[u32]) -> Packet {
        assert!(
            (1..=4).contains(&words.len()),
            "a UMP packet has 1–4 words, got {}",
            words.len()
        );
        let mut buf = [0u32; 4];
        buf[..words.len()].copy_from_slice(words);
        Packet {
            words: buf,
            len: words.len() as u8,
        }
    }

    /// The packet's words.
    pub fn words(&self) -> &[u32] {
        &self.words[..self.len as usize]
    }

    /// Word 0 (always present).
    pub fn word0(&self) -> u32 {
        self.words[0]
    }

    /// Word at `i`, or 0 if the packet is shorter than that.
    pub fn word(&self, i: usize) -> u32 {
        self.words.get(i).copied().unwrap_or(0)
    }

    /// Number of 32-bit words.
    pub fn len(&self) -> usize {
        self.len as usize
    }

    /// Always false: a valid UMP packet has at least one word. Present to satisfy
    /// the `len`/`is_empty` convention.
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// The Message Type nibble (top 4 bits of word 0).
    pub fn message_type(&self) -> u8 {
        message_type(self.words[0])
    }
}

impl std::fmt::Debug for Packet {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Packet[")?;
        for (i, w) in self.words().iter().enumerate() {
            if i > 0 {
                write!(f, " ")?;
            }
            write!(f, "{w:08X}")?;
        }
        write!(f, "]")
    }
}

/// Message Type nibble of a word-0 value.
pub const fn message_type(word0: u32) -> u8 {
    (word0 >> 28) as u8
}

/// Number of 32-bit words in a UMP packet, given its Message Type nibble.
///
/// Per the UMP spec the size is fixed per type:
/// - 1 word  (32-bit): 0x0 Utility, 0x1 System, 0x2 MIDI 1.0 CV, 0x6/0x7 reserved
/// - 2 words (64-bit): 0x3 Data/SysEx7, 0x4 MIDI 2.0 CV, 0x8/0x9/0xA reserved
/// - 3 words (96-bit): 0xB/0xC reserved
/// - 4 words (128-bit): 0x5 Data/SysEx8, 0xD Flex Data, 0xE reserved, 0xF Stream
pub const fn word_count(message_type: u8) -> usize {
    match message_type & 0x0F {
        0x0 | 0x1 | 0x2 | 0x6 | 0x7 => 1,
        0x3 | 0x4 | 0x8 | 0x9 | 0xA => 2,
        0xB | 0xC => 3,
        _ => 4,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_match_spec() {
        assert_eq!(word_count(0x0), 1); // utility
        assert_eq!(word_count(0x2), 1); // midi 1.0 cv
        assert_eq!(word_count(0x3), 2); // sysex7
        assert_eq!(word_count(0x4), 2); // midi 2.0 cv
        assert_eq!(word_count(0x5), 4); // sysex8
        assert_eq!(word_count(0xD), 4); // flex data
        assert_eq!(word_count(0xF), 4); // stream
    }

    #[test]
    fn packet_reports_type_and_words() {
        let p = Packet::new(&[0x4091_3C00, 0xF000_0000]);
        assert_eq!(p.message_type(), 0x4);
        assert_eq!(p.len(), 2);
        assert_eq!(p.word(1), 0xF000_0000);
        assert_eq!(p.word(3), 0); // out of range -> 0
    }
}
