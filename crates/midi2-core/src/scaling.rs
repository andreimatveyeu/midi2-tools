//! Min-center-max preserving resolution scaling, per the MIDI 2.0 UMP &
//! Protocol specification (section "Conversions Between MIDI 1.0 and MIDI 2.0").
//!
//! Up-scaling a 7-bit value to 16/32 bits is *not* a naive left shift: the spec
//! requires that the minimum (0), centre (the value with only the top bit set)
//! and maximum (all bits set) map exactly onto the destination's min/centre/max.
//! The algorithm bit-shifts the value into the high bits, then replicates the
//! sub-centre bit pattern downward to fill the new low bits — but only for the
//! upper half of the range, so the centre is preserved.
//!
//! Down-scaling is the exact inverse for any value produced by `scale_up`: the
//! original value lives in the top `dst_bits` bits, so a right shift recovers it.
//! This is what makes `from-smf | to-smf` round-trip 7-bit values exactly.

/// Up-scale `value` from `src_bits` of resolution to `dst_bits`.
///
/// Requires `src_bits <= dst_bits <= 32` and `src_bits >= 1`.
pub fn scale_up(value: u32, src_bits: u8, dst_bits: u8) -> u32 {
    debug_assert!(src_bits >= 1 && src_bits <= dst_bits && dst_bits <= 32);
    if src_bits == dst_bits {
        return value;
    }
    let scale_bits = dst_bits - src_bits;
    let mut bit_shifted = value << scale_bits;
    let src_center = 1u32 << (src_bits - 1);
    if value <= src_center {
        // Lower half (and exact centre): plain shift keeps min and centre exact.
        return bit_shifted;
    }
    // Upper half: replicate the bits below the centre into the freed low bits so
    // that an all-ones source maps to an all-ones destination.
    let repeat_bits = src_bits - 1;
    let repeat_mask = (1u32 << repeat_bits) - 1;
    let mut repeat = value & repeat_mask;
    if scale_bits > repeat_bits {
        repeat <<= scale_bits - repeat_bits;
    } else {
        repeat >>= repeat_bits - scale_bits;
    }
    while repeat != 0 {
        bit_shifted |= repeat;
        repeat >>= repeat_bits;
    }
    bit_shifted
}

/// Down-scale `value` from `src_bits` to `dst_bits` by dropping the low bits.
///
/// Exact inverse of [`scale_up`] for any value it produced.
pub fn scale_down(value: u32, src_bits: u8, dst_bits: u8) -> u32 {
    debug_assert!(dst_bits >= 1 && dst_bits <= src_bits && src_bits <= 32);
    value >> (src_bits - dst_bits)
}

/// 7-bit MIDI 1.0 velocity/value to 16-bit MIDI 2.0 velocity.
pub fn up_7_to_16(v: u8) -> u16 {
    scale_up(v as u32, 7, 16) as u16
}

/// 7-bit MIDI 1.0 value to 32-bit MIDI 2.0 controller value.
pub fn up_7_to_32(v: u8) -> u32 {
    scale_up(v as u32, 7, 32)
}

/// 14-bit MIDI 1.0 pitch-bend to 32-bit MIDI 2.0 pitch-bend.
pub fn up_14_to_32(v: u16) -> u32 {
    scale_up(v as u32, 14, 32)
}

/// 16-bit MIDI 2.0 velocity down to 7 bits.
pub fn down_16_to_7(v: u16) -> u8 {
    scale_down(v as u32, 16, 7) as u8
}

/// 32-bit MIDI 2.0 controller value down to 7 bits.
pub fn down_32_to_7(v: u32) -> u8 {
    scale_down(v, 32, 7) as u8
}

/// 32-bit MIDI 2.0 pitch-bend down to 14 bits.
pub fn down_32_to_14(v: u32) -> u16 {
    scale_down(v, 32, 14) as u16
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn endpoints_and_centre_preserved_7_to_16() {
        assert_eq!(up_7_to_16(0), 0x0000);
        assert_eq!(up_7_to_16(0x40), 0x8000); // centre -> centre
        assert_eq!(up_7_to_16(0x7F), 0xFFFF); // max -> max
    }

    #[test]
    fn endpoints_and_centre_preserved_7_to_32() {
        assert_eq!(up_7_to_32(0), 0x0000_0000);
        assert_eq!(up_7_to_32(0x40), 0x8000_0000);
        assert_eq!(up_7_to_32(0x7F), 0xFFFF_FFFF);
    }

    #[test]
    fn pitch_bend_14_to_32_endpoints() {
        assert_eq!(up_14_to_32(0), 0);
        assert_eq!(up_14_to_32(0x2000), 0x8000_0000); // centre
        assert_eq!(up_14_to_32(0x3FFF), 0xFFFF_FFFF);
    }

    #[test]
    fn roundtrip_7_to_16_exact_for_all() {
        for v in 0u8..=0x7F {
            assert_eq!(down_16_to_7(up_7_to_16(v)), v, "v={v}");
        }
    }

    #[test]
    fn roundtrip_7_to_32_exact_for_all() {
        for v in 0u8..=0x7F {
            assert_eq!(down_32_to_7(up_7_to_32(v)), v, "v={v}");
        }
    }

    #[test]
    fn roundtrip_14_to_32_exact_for_all() {
        for v in 0u16..=0x3FFF {
            assert_eq!(down_32_to_14(up_14_to_32(v)), v, "v={v}");
        }
    }
}
