//! `midi2-inspector` — dump a `.midi2` MIDI Clip File's UMP stream as text.
//!
//! The file framing comes from `midi2_core::clip`; each packet is then decoded
//! with the `midi2` crate's typed [`UmpMessage`] wrappers and pretty-printed.
//! Delta Clockstamp messages are folded into a running tick counter.

#![forbid(unsafe_code)]

use std::path::PathBuf;

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};

use midi2::prelude::*;
use midi2::{channel_voice1, channel_voice2, flex_data, utility};
use midi2_core::{read_clip, Packet};

#[derive(Parser)]
#[command(
    name = "midi2-inspector",
    version,
    about = "Pretty-print a .midi2 (SMF2CLIP) MIDI Clip File's UMP stream"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Decode and print a MIDI Clip File.
    Dump {
        /// The `.midi2` file to inspect.
        file: PathBuf,
        /// Emit machine-readable CSV instead of the aligned human view.
        #[arg(long)]
        csv: bool,
    },
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    match cli.command {
        Command::Dump { file, csv } => dump(&file, csv),
    }
}

fn dump(file: &PathBuf, csv: bool) -> Result<()> {
    let bytes = std::fs::read(file).with_context(|| format!("reading {}", file.display()))?;
    let packets = read_clip(&bytes)
        .with_context(|| format!("parsing {} as a MIDI Clip File", file.display()))?;

    if csv {
        println!("tick,kind,group,channel,p1,p2,raw");
    } else {
        println!("SMF2CLIP  (MIDI Clip File)  {} packets", packets.len());
    }

    let mut tick: u64 = 0;
    for p in &packets {
        match UmpMessage::try_from(p.words()) {
            // Delta Clockstamps advance the clock; they aren't shown as a row.
            Ok(UmpMessage::Utility(utility::Utility::DeltaClockstamp(d))) => {
                tick += u32::from(d.time_data()) as u64;
            }
            Ok(msg) => {
                let row = describe(&msg);
                if csv {
                    print_csv(tick, &row, p);
                } else {
                    print_human(tick, &row);
                }
            }
            Err(e) => {
                let raw = raw_hex(p);
                if csv {
                    println!("{tick},unparseable,,,,,{raw}");
                } else {
                    println!("  t={tick:<9} <unparseable: {e:?}>  raw={raw}");
                }
            }
        }
    }
    if !csv {
        println!("  t={tick:<9} (end of stream)");
    }
    Ok(())
}

fn print_human(tick: u64, r: &Row) {
    let prefix = match (&r.group, &r.channel) {
        (Some(g), Some(c)) => format!("grp={g} ch={c:<2} "),
        (Some(g), None) => format!("grp={g}        "),
        _ => String::new(),
    };
    if r.detail.is_empty() {
        println!("  t={tick:<9} {prefix}{}", r.kind);
    } else {
        println!("  t={tick:<9} {prefix}{:<16} {}", r.kind, r.detail);
    }
}

fn print_csv(tick: u64, r: &Row, p: &Packet) {
    println!(
        "{tick},{},{},{},{},{},{}",
        r.kind,
        opt(&r.group),
        opt(&r.channel),
        opt(&r.p1),
        opt(&r.p2),
        raw_hex(p),
    );
}

fn opt(v: &Option<String>) -> &str {
    v.as_deref().unwrap_or("")
}

fn raw_hex(p: &Packet) -> String {
    p.words()
        .iter()
        .map(|w| format!("{w:08X}"))
        .collect::<Vec<_>>()
        .join(" ")
}

/// A decoded row: a short kind tag, optional group/channel/params for CSV, and a
/// human-readable detail string.
struct Row {
    kind: &'static str,
    group: Option<String>,
    channel: Option<String>,
    p1: Option<String>,
    p2: Option<String>,
    detail: String,
}

impl Row {
    fn bare(kind: &'static str) -> Row {
        Row {
            kind,
            group: None,
            channel: None,
            p1: None,
            p2: None,
            detail: String::new(),
        }
    }
}

fn describe(msg: &UmpMessage<&[u32]>) -> Row {
    match msg {
        UmpMessage::Utility(m) => describe_utility(m),
        UmpMessage::ChannelVoice2(m) => describe_cv2(m),
        UmpMessage::ChannelVoice1(m) => describe_cv1(m),
        UmpMessage::FlexData(m) => describe_flex(m),
        UmpMessage::UmpStream(m) => describe_stream(m),
        UmpMessage::Sysex7(m) => grouped("Data (SysEx7)", m.group()),
        UmpMessage::Sysex8(m) => grouped("Data (SysEx8)", m.group()),
        UmpMessage::SystemCommon(m) => grouped("System", m.group()),
        _ => Row::bare("Unknown"),
    }
}

fn grouped(kind: &'static str, group: u4) -> Row {
    Row {
        group: Some(group.to_string()),
        ..Row::bare(kind)
    }
}

fn describe_utility(m: &utility::Utility<&[u32]>) -> Row {
    use utility::Utility::*;
    match m {
        NoOp(_) => Row::bare("No-op"),
        Clock(_) => Row::bare("JR Clock"),
        Timestamp(_) => Row::bare("JR Timestamp"),
        DeltaClockstampTpq(t) => {
            let tpq = t.time_data();
            Row {
                p1: Some(tpq.to_string()),
                detail: format!("ticks_per_quarter={tpq}"),
                ..Row::bare("DCTPQ")
            }
        }
        // DeltaClockstamp is folded into the running clock by the caller.
        DeltaClockstamp(d) => {
            let t = u32::from(d.time_data());
            Row {
                p1: Some(t.to_string()),
                detail: format!("ticks={t}"),
                ..Row::bare("Delta Clockstamp")
            }
        }
        _ => Row::bare("Utility"),
    }
}

fn describe_cv2(m: &channel_voice2::ChannelVoice2<&[u32]>) -> Row {
    use channel_voice2::ChannelVoice2::*;
    let group = m.group().to_string();
    let channel = m.channel().to_string();
    let row = |kind: &'static str, p1: Option<String>, p2: Option<String>, detail: String| Row {
        kind,
        group: Some(group.clone()),
        channel: Some(channel.clone()),
        p1,
        p2,
        detail,
    };
    match m {
        NoteOn(n) => {
            let note = n.note_number();
            let vel = n.velocity();
            row(
                "Note On",
                Some(note.to_string()),
                Some(vel.to_string()),
                format!(
                    "note={note} vel=0x{vel:04X} (16-bit) {}",
                    attr(n.attribute())
                ),
            )
        }
        NoteOff(n) => {
            let note = n.note_number();
            let vel = n.velocity();
            row(
                "Note Off",
                Some(note.to_string()),
                Some(vel.to_string()),
                format!(
                    "note={note} vel=0x{vel:04X} (16-bit) {}",
                    attr(n.attribute())
                ),
            )
        }
        ControlChange(c) => {
            let cc = c.control();
            let v = c.control_change_data();
            row(
                "Control Change",
                Some(cc.to_string()),
                Some(v.to_string()),
                format!("cc={cc} val=0x{v:08X} (32-bit)"),
            )
        }
        ProgramChange(pc) => {
            let prog = pc.program();
            let detail = match pc.bank() {
                Some(b) => format!("program={prog} bank=0x{:04X}", u16::from(b)),
                None => format!("program={prog}"),
            };
            row("Program Change", Some(prog.to_string()), None, detail)
        }
        ChannelPressure(c) => {
            let v = c.channel_pressure_data();
            row(
                "Channel Pressure",
                Some(v.to_string()),
                None,
                format!("val=0x{v:08X} (32-bit)"),
            )
        }
        ChannelPitchBend(c) => {
            let v = c.pitch_bend_data();
            row(
                "Pitch Bend",
                Some(v.to_string()),
                None,
                format!("val=0x{v:08X} (32-bit)"),
            )
        }
        KeyPressure(k) => {
            let note = k.note_number();
            let v = k.key_pressure_data();
            row(
                "Poly Pressure",
                Some(note.to_string()),
                Some(v.to_string()),
                format!("note={note} val=0x{v:08X} (32-bit)"),
            )
        }
        // Per-note and RPN/NRPN controllers: show the family name, no detail.
        _ => row("MIDI2 CV", None, None, String::new()),
    }
}

fn describe_cv1(m: &channel_voice1::ChannelVoice1<&[u32]>) -> Row {
    use channel_voice1::ChannelVoice1::*;
    let group = m.group().to_string();
    let channel = m.channel().to_string();
    let row = |kind: &'static str, p1: Option<String>, p2: Option<String>, detail: String| Row {
        kind,
        group: Some(group.clone()),
        channel: Some(channel.clone()),
        p1,
        p2,
        detail,
    };
    match m {
        NoteOn(n) => {
            let (note, vel) = (n.note_number(), n.velocity());
            row(
                "Note On [M1]",
                Some(note.to_string()),
                Some(vel.to_string()),
                format!("note={note} vel={vel}"),
            )
        }
        NoteOff(n) => {
            let (note, vel) = (n.note_number(), n.velocity());
            row(
                "Note Off [M1]",
                Some(note.to_string()),
                Some(vel.to_string()),
                format!("note={note} vel={vel}"),
            )
        }
        ControlChange(c) => {
            let (cc, v) = (c.control(), c.control_data());
            row(
                "Control Change [M1]",
                Some(cc.to_string()),
                Some(v.to_string()),
                format!("cc={cc} val={v}"),
            )
        }
        ProgramChange(pc) => {
            let prog = pc.program();
            row(
                "Program Change [M1]",
                Some(prog.to_string()),
                None,
                format!("program={prog}"),
            )
        }
        ChannelPressure(c) => {
            let v = c.pressure();
            row(
                "Channel Pressure [M1]",
                Some(v.to_string()),
                None,
                format!("val={v}"),
            )
        }
        KeyPressure(k) => {
            let (note, v) = (k.note_number(), k.pressure());
            row(
                "Poly Pressure [M1]",
                Some(note.to_string()),
                Some(v.to_string()),
                format!("note={note} val={v}"),
            )
        }
        PitchBend(p) => {
            let v = p.bend();
            row(
                "Pitch Bend [M1]",
                Some(v.to_string()),
                None,
                format!("val={v} (14-bit)"),
            )
        }
    }
}

fn describe_flex(m: &flex_data::FlexData<&[u32]>) -> Row {
    use flex_data::FlexData::*;
    let group = m.group().to_string();
    match m {
        SetTempo(t) => {
            let ten_ns = t.number_of_10_nanosecond_units_per_quarter_note();
            let us_per_qn = ten_ns as f64 / 100.0;
            let bpm = if us_per_qn > 0.0 {
                60_000_000.0 / us_per_qn
            } else {
                0.0
            };
            Row {
                group: Some(group),
                p1: Some(ten_ns.to_string()),
                detail: format!("Set Tempo  {bpm:.2} BPM ({ten_ns} x10ns/qn)"),
                ..Row::bare("Flex")
            }
        }
        _ => Row {
            group: Some(group),
            ..Row::bare("Flex Data")
        },
    }
}

fn describe_stream(m: &midi2::ump_stream::UmpStream<&[u32]>) -> Row {
    use midi2::ump_stream::UmpStream::*;
    match m {
        StartOfClip(_) => Row::bare("Start of Clip"),
        EndOfClip(_) => Row::bare("End of Clip"),
        _ => Row::bare("UMP Stream"),
    }
}

fn attr(a: Option<channel_voice2::NoteAttribute>) -> String {
    match a {
        None => "attr=none".to_string(),
        Some(x) => format!("attr={x:?}"),
    }
}
