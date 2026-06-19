//! `midi2-convert` — convert between Standard MIDI File (`.mid`, SMF 1.0) and the
//! MIDI 2.0 MIDI Clip File (`.midi2`, `SMF2CLIP`).
//!
//! `from-smf` upscales 7-bit values to MIDI 2.0's 16/32-bit resolution; `to-smf`
//! downscales back. The scaling (`midi2_core::scaling`) is exact-inverse, so
//! `from-smf | to-smf` returns the original 7-bit values unchanged.
//!
//! UMP messages are built and parsed with the `midi2` crate's typed wrappers;
//! `midly` handles the SMF 1.0 side; `midi2_core` provides the SMF2CLIP framing.

#![forbid(unsafe_code)]

use std::path::PathBuf;

use anyhow::{bail, Context, Result};
use clap::{Parser, Subcommand};

use midi2::prelude::*;
use midi2::{channel_voice1, channel_voice2 as cv2, flex_data, utility};

use midi2_core::clip::{dctpq, delta_clockstamps, end_of_clip, start_of_clip};
use midi2_core::scaling::{
    down_16_to_7, down_32_to_14, down_32_to_7, up_14_to_32, up_7_to_16, up_7_to_32,
};
use midi2_core::{read_clip, write_clip, Packet};

// `midly` defines its own restricted-int types that share names with `midi2`'s
// `ux` types, so alias the `midly` ones to keep both in scope unambiguously.
use midly::num::{u15 as smf_u15, u24 as smf_u24, u28 as smf_u28, u4 as smf_u4, u7 as smf_u7};
use midly::{Format, Header, MetaMessage, MidiMessage, Smf, Timing, TrackEvent, TrackEventKind};

/// All UMP traffic goes on group 0 — SMF 1.0 has no UMP groups, and a single
/// clip naturally maps to one group.
const GROUP: u8 = 0;

#[derive(Parser)]
#[command(
    name = "midi2-convert",
    version,
    about = "Convert between .mid (SMF 1.0) and .midi2 (MIDI 2.0 Clip File)"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// `.mid` → `.midi2`: wrap events as UMP and upscale 7-bit values.
    FromSmf { input: PathBuf, output: PathBuf },
    /// `.midi2` → `.mid`: downscale to 7-bit and re-serialise SMF 1.0.
    ToSmf { input: PathBuf, output: PathBuf },
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    match cli.command {
        Command::FromSmf { input, output } => {
            let bytes =
                std::fs::read(&input).with_context(|| format!("reading {}", input.display()))?;
            let (clip, report) = smf_to_clip(&bytes)?;
            std::fs::write(&output, &clip)
                .with_context(|| format!("writing {}", output.display()))?;
            eprintln!(
                "wrote {} ({} UMP packets){}",
                output.display(),
                report.count,
                report.note()
            );
        }
        Command::ToSmf { input, output } => {
            let bytes =
                std::fs::read(&input).with_context(|| format!("reading {}", input.display()))?;
            let (smf, report) = clip_to_smf(&bytes)?;
            std::fs::write(&output, &smf)
                .with_context(|| format!("writing {}", output.display()))?;
            eprintln!(
                "wrote {} ({} events){}",
                output.display(),
                report.count,
                report.note()
            );
        }
    }
    Ok(())
}

/// Summary counters for the friendly final line.
struct Report {
    count: usize,
    dropped: usize,
}

impl Report {
    fn note(&self) -> String {
        if self.dropped == 0 {
            String::new()
        } else {
            format!(
                ", {} message(s) dropped (no equivalent in the other format)",
                self.dropped
            )
        }
    }
}

// --- .mid -> .midi2 ----------------------------------------------------------

fn smf_to_clip(smf_bytes: &[u8]) -> Result<(Vec<u8>, Report)> {
    let smf = Smf::parse(smf_bytes).context("parsing input as a Standard MIDI File")?;

    let ticks_per_quarter = match smf.header.timing {
        Timing::Metrical(t) => t.as_int(),
        Timing::Timecode(..) => {
            bail!("SMPTE timecode timing is not supported; only metrical (ticks-per-quarter) SMF files")
        }
    };

    // Flatten every track to absolute ticks, then merge into one ordered stream.
    // Sort key (tick, track, order) is stable and keeps each track's order.
    let mut events: Vec<(u64, usize, usize, TrackEventKind)> = Vec::new();
    for (ti, track) in smf.tracks.iter().enumerate() {
        let mut abs: u64 = 0;
        for (oi, te) in track.iter().enumerate() {
            abs += te.delta.as_int() as u64;
            events.push((abs, ti, oi, te.kind));
        }
    }
    events.sort_by_key(|(abs, ti, oi, _)| (*abs, *ti, *oi));

    let mut packets = vec![start_of_clip(), dctpq(ticks_per_quarter)];
    let mut last_tick: u64 = 0;
    let mut dropped = 0usize;

    for (abs, _, _, kind) in events {
        let produced = convert_event(kind);
        if produced.is_empty() {
            if matches!(kind, TrackEventKind::SysEx(_) | TrackEventKind::Escape(_)) {
                dropped += 1;
            }
            continue;
        }
        packets.extend(delta_clockstamps((abs - last_tick) as u32));
        packets.extend(produced);
        last_tick = abs;
    }
    packets.push(end_of_clip());

    Ok((
        write_clip(&packets),
        Report {
            count: packets.len(),
            dropped,
        },
    ))
}

/// Map a single SMF event to zero or more UMP packets (upscaling values).
fn convert_event(kind: TrackEventKind) -> Vec<Packet> {
    let TrackEventKind::Midi { channel, message } = kind else {
        // Preserve tempo as a Flex Data Set Tempo message (10-ns units per quarter).
        if let TrackEventKind::Meta(MetaMessage::Tempo(us_per_qn)) = kind {
            let ten_ns = (us_per_qn.as_int() as u64 * 100).min(u32::MAX as u64) as u32;
            let mut m = flex_data::SetTempo::<[u32; 4]>::new();
            m.set_group(u4::new(GROUP));
            m.set_number_of_10_nanosecond_units_per_quarter_note(ten_ns);
            return vec![Packet::new(m.data())];
        }
        return Vec::new();
    };

    let g = u4::new(GROUP);
    let ch = u4::new(channel.as_int());
    let pkt = match message {
        MidiMessage::NoteOff { key, vel } => {
            let mut m = cv2::NoteOff::<[u32; 4]>::new();
            m.set_group(g);
            m.set_channel(ch);
            m.set_note_number(u7::new(key.as_int()));
            m.set_velocity(up_7_to_16(vel.as_int()));
            Packet::new(m.data())
        }
        MidiMessage::NoteOn { key, vel } => {
            let mut m = cv2::NoteOn::<[u32; 4]>::new();
            m.set_group(g);
            m.set_channel(ch);
            m.set_note_number(u7::new(key.as_int()));
            m.set_velocity(up_7_to_16(vel.as_int()));
            Packet::new(m.data())
        }
        MidiMessage::Aftertouch { key, vel } => {
            let mut m = cv2::KeyPressure::<[u32; 4]>::new();
            m.set_group(g);
            m.set_channel(ch);
            m.set_note_number(u7::new(key.as_int()));
            m.set_key_pressure_data(up_7_to_32(vel.as_int()));
            Packet::new(m.data())
        }
        MidiMessage::Controller { controller, value } => {
            let mut m = cv2::ControlChange::<[u32; 4]>::new();
            m.set_group(g);
            m.set_channel(ch);
            m.set_control(u7::new(controller.as_int()));
            m.set_control_change_data(up_7_to_32(value.as_int()));
            Packet::new(m.data())
        }
        MidiMessage::ProgramChange { program } => {
            let mut m = cv2::ProgramChange::<[u32; 4]>::new();
            m.set_group(g);
            m.set_channel(ch);
            m.set_program(u7::new(program.as_int()));
            Packet::new(m.data())
        }
        MidiMessage::ChannelAftertouch { vel } => {
            let mut m = cv2::ChannelPressure::<[u32; 4]>::new();
            m.set_group(g);
            m.set_channel(ch);
            m.set_channel_pressure_data(up_7_to_32(vel.as_int()));
            Packet::new(m.data())
        }
        MidiMessage::PitchBend { bend } => {
            let mut m = cv2::ChannelPitchBend::<[u32; 4]>::new();
            m.set_group(g);
            m.set_channel(ch);
            m.set_pitch_bend_data(up_14_to_32(bend.0.as_int()));
            Packet::new(m.data())
        }
    };
    vec![pkt]
}

// --- .midi2 -> .mid ----------------------------------------------------------

fn clip_to_smf(clip_bytes: &[u8]) -> Result<(Vec<u8>, Report)> {
    let packets = read_clip(clip_bytes).context("parsing input as a MIDI Clip File")?;

    let mut ticks_per_quarter: u16 = 480; // SMF default if the clip omits DCTPQ
    let mut tick: u64 = 0;
    let mut last_tick: u64 = 0;
    let mut track: Vec<TrackEvent<'static>> = Vec::new();
    let mut dropped = 0usize;

    let push = |abs: u64, kind, track: &mut Vec<TrackEvent<'static>>, last: &mut u64| {
        track.push(TrackEvent {
            delta: smf_u28::new((abs - *last) as u32),
            kind,
        });
        *last = abs;
    };

    for p in &packets {
        let Ok(msg) = UmpMessage::try_from(p.words()) else {
            continue; // skip packets the midi2 crate can't parse
        };
        match msg {
            UmpMessage::Utility(utility::Utility::DeltaClockstamp(d)) => {
                tick += u32::from(d.time_data()) as u64;
            }
            UmpMessage::Utility(utility::Utility::DeltaClockstampTpq(t)) => {
                ticks_per_quarter = t.time_data();
            }
            UmpMessage::ChannelVoice2(m) => {
                let kinds = downconvert_cv2(&m);
                if kinds.is_empty() {
                    dropped += 1;
                }
                for kind in kinds {
                    push(tick, kind, &mut track, &mut last_tick);
                }
            }
            UmpMessage::ChannelVoice1(m) => {
                if let Some(kind) = passthrough_cv1(&m) {
                    push(tick, kind, &mut track, &mut last_tick);
                }
            }
            UmpMessage::FlexData(flex_data::FlexData::SetTempo(t)) => {
                let ten_ns = t.number_of_10_nanosecond_units_per_quarter_note();
                let us = (ten_ns / 100).min(0x00FF_FFFF);
                push(
                    tick,
                    TrackEventKind::Meta(MetaMessage::Tempo(smf_u24::new(us))),
                    &mut track,
                    &mut last_tick,
                );
            }
            _ => {}
        }
    }

    track.push(TrackEvent {
        delta: smf_u28::new(0),
        kind: TrackEventKind::Meta(MetaMessage::EndOfTrack),
    });
    let event_count = track.len();

    let mut smf = Smf::new(Header::new(
        Format::SingleTrack,
        Timing::Metrical(smf_u15::new(ticks_per_quarter)),
    ));
    smf.tracks.push(track);

    let mut out = Vec::new();
    smf.write_std(&mut out)
        .context("serialising Standard MIDI File")?;

    Ok((
        out,
        Report {
            count: event_count,
            dropped,
        },
    ))
}

/// Down-convert a MIDI 2.0 channel-voice message to one or more SMF events.
/// Returns empty for messages with no MIDI 1.0 equivalent (per-note, RPN/NRPN…).
fn downconvert_cv2(m: &cv2::ChannelVoice2<&[u32]>) -> Vec<TrackEventKind<'static>> {
    use cv2::ChannelVoice2::*;
    let ch = smf_u4::new(u8::from(m.channel()));
    let midi = |message| TrackEventKind::Midi {
        channel: ch,
        message,
    };
    match m {
        NoteOff(n) => vec![midi(MidiMessage::NoteOff {
            key: smf_u7::new(u8::from(n.note_number())),
            vel: smf_u7::new(down_16_to_7(n.velocity())),
        })],
        NoteOn(n) => vec![midi(MidiMessage::NoteOn {
            key: smf_u7::new(u8::from(n.note_number())),
            vel: smf_u7::new(down_16_to_7(n.velocity())),
        })],
        KeyPressure(k) => vec![midi(MidiMessage::Aftertouch {
            key: smf_u7::new(u8::from(k.note_number())),
            vel: smf_u7::new(down_32_to_7(k.key_pressure_data())),
        })],
        ControlChange(c) => vec![midi(MidiMessage::Controller {
            controller: smf_u7::new(u8::from(c.control())),
            value: smf_u7::new(down_32_to_7(c.control_change_data())),
        })],
        ProgramChange(pc) => {
            let mut out = Vec::new();
            if let Some(bank) = pc.bank() {
                // Bank Select MSB (CC0) + LSB (CC32) precede the program change.
                let bank = u16::from(bank);
                out.push(midi(MidiMessage::Controller {
                    controller: smf_u7::new(0),
                    value: smf_u7::new((bank >> 7) as u8 & 0x7F),
                }));
                out.push(midi(MidiMessage::Controller {
                    controller: smf_u7::new(32),
                    value: smf_u7::new(bank as u8 & 0x7F),
                }));
            }
            out.push(midi(MidiMessage::ProgramChange {
                program: smf_u7::new(u8::from(pc.program())),
            }));
            out
        }
        ChannelPressure(c) => vec![midi(MidiMessage::ChannelAftertouch {
            vel: smf_u7::new(down_32_to_7(c.channel_pressure_data())),
        })],
        ChannelPitchBend(c) => vec![midi(MidiMessage::PitchBend {
            bend: midly::PitchBend(midly::num::u14::new(down_32_to_14(c.pitch_bend_data()))),
        })],
        _ => Vec::new(),
    }
}

/// Pass a MIDI 1.0 channel-voice UMP message straight through (already 7-bit).
fn passthrough_cv1(m: &channel_voice1::ChannelVoice1<&[u32]>) -> Option<TrackEventKind<'static>> {
    use channel_voice1::ChannelVoice1::*;
    let ch = smf_u4::new(u8::from(m.channel()));
    let midi = |message| TrackEventKind::Midi {
        channel: ch,
        message,
    };
    let message = match m {
        NoteOff(n) => MidiMessage::NoteOff {
            key: smf_u7::new(u8::from(n.note_number())),
            vel: smf_u7::new(u8::from(n.velocity())),
        },
        NoteOn(n) => MidiMessage::NoteOn {
            key: smf_u7::new(u8::from(n.note_number())),
            vel: smf_u7::new(u8::from(n.velocity())),
        },
        KeyPressure(k) => MidiMessage::Aftertouch {
            key: smf_u7::new(u8::from(k.note_number())),
            vel: smf_u7::new(u8::from(k.pressure())),
        },
        ControlChange(c) => MidiMessage::Controller {
            controller: smf_u7::new(u8::from(c.control())),
            value: smf_u7::new(u8::from(c.control_data())),
        },
        ProgramChange(pc) => MidiMessage::ProgramChange {
            program: smf_u7::new(u8::from(pc.program())),
        },
        ChannelPressure(c) => MidiMessage::ChannelAftertouch {
            vel: smf_u7::new(u8::from(c.pressure())),
        },
        PitchBend(p) => MidiMessage::PitchBend {
            bend: midly::PitchBend(midly::num::u14::new(u16::from(p.bend()))),
        },
    };
    Some(midi(message))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Build a small in-memory SMF for round-trip testing.
    fn sample_smf() -> Vec<u8> {
        let mut track: Vec<TrackEvent<'static>> = Vec::new();
        let midi = |delta: u32, channel: u8, message| TrackEvent {
            delta: smf_u28::new(delta),
            kind: TrackEventKind::Midi {
                channel: smf_u4::new(channel),
                message,
            },
        };
        track.push(TrackEvent {
            delta: smf_u28::new(0),
            kind: TrackEventKind::Meta(MetaMessage::Tempo(smf_u24::new(500_000))), // 120 BPM
        });
        track.push(midi(
            0,
            0,
            MidiMessage::ProgramChange {
                program: smf_u7::new(42),
            },
        ));
        track.push(midi(
            0,
            0,
            MidiMessage::Controller {
                controller: smf_u7::new(74),
                value: smf_u7::new(127),
            },
        ));
        track.push(midi(
            0,
            0,
            MidiMessage::NoteOn {
                key: smf_u7::new(60),
                vel: smf_u7::new(100),
            },
        ));
        track.push(midi(
            0,
            1,
            MidiMessage::NoteOn {
                key: smf_u7::new(64),
                vel: smf_u7::new(1),
            },
        ));
        track.push(midi(
            0,
            0,
            MidiMessage::PitchBend {
                bend: midly::PitchBend::from_int(1234),
            },
        ));
        track.push(midi(
            480,
            0,
            MidiMessage::NoteOff {
                key: smf_u7::new(60),
                vel: smf_u7::new(0),
            },
        ));
        track.push(midi(
            0,
            1,
            MidiMessage::NoteOff {
                key: smf_u7::new(64),
                vel: smf_u7::new(64),
            },
        ));
        track.push(TrackEvent {
            delta: smf_u28::new(0),
            kind: TrackEventKind::Meta(MetaMessage::EndOfTrack),
        });

        let mut smf = Smf::new(Header::new(
            Format::SingleTrack,
            Timing::Metrical(smf_u15::new(480)),
        ));
        smf.tracks.push(track);
        let mut out = Vec::new();
        smf.write_std(&mut out).unwrap();
        out
    }

    /// Extract a comparable list of (abs_tick, channel, message) plus tempos,
    /// ignoring track structure and meta ordering.
    fn musical_events(smf_bytes: &[u8]) -> (Vec<(u64, u8, MidiMessage)>, Vec<u32>) {
        let smf = Smf::parse(smf_bytes).unwrap();
        let mut events = Vec::new();
        let mut tempos = Vec::new();
        for track in &smf.tracks {
            let mut abs = 0u64;
            for te in track {
                abs += te.delta.as_int() as u64;
                match te.kind {
                    TrackEventKind::Midi { channel, message } => {
                        events.push((abs, channel.as_int(), message))
                    }
                    TrackEventKind::Meta(MetaMessage::Tempo(t)) => tempos.push(t.as_int()),
                    _ => {}
                }
            }
        }
        events.sort_by_key(|(t, c, _)| (*t, *c));
        (events, tempos)
    }

    #[test]
    fn roundtrip_preserves_values_exactly() {
        let smf = sample_smf();
        let (clip, _) = smf_to_clip(&smf).unwrap();
        assert_eq!(&clip[..8], b"SMF2CLIP");
        let (smf2, _) = clip_to_smf(&clip).unwrap();

        let (orig, orig_tempo) = musical_events(&smf);
        let (back, back_tempo) = musical_events(&smf2);

        assert_eq!(orig.len(), back.len(), "event count changed");
        for (a, b) in orig.iter().zip(back.iter()) {
            assert_eq!(a, b, "event mismatch:\n  orig={a:?}\n  back={b:?}");
        }
        assert_eq!(orig_tempo, back_tempo, "tempo not preserved");
    }

    #[test]
    fn from_smf_emits_high_res_values() {
        let smf = sample_smf();
        let (clip, _) = smf_to_clip(&smf).unwrap();
        let packets = read_clip(&clip).unwrap();
        // CC value 127 must upscale to full-scale 0xFFFF_FFFF, not a bit-shift.
        let full_scale_cc = packets.iter().any(|p| {
            matches!(
                UmpMessage::try_from(p.words()),
                Ok(UmpMessage::ChannelVoice2(cv2::ChannelVoice2::ControlChange(ref c)))
                    if c.control_change_data() == 0xFFFF_FFFF
            )
        });
        assert!(full_scale_cc, "expected a full-scale upscaled CC value");
    }
}
