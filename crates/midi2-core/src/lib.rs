//! Shared core for the **midi2-tools** CLIs.
//!
//! This crate owns the pieces the [`midi2`] crate does not provide:
//!
//! - [`clip`] — `SMF2CLIP` (MIDI Clip File) read/write, including framing the
//!   flat UMP byte stream into packets and builders for the structural / timing
//!   packets a clip needs.
//! - [`scaling`] — the MIDI 2.0 spec's min-center-max 7↔16/32-bit resolution
//!   scaling, used when converting between MIDI 1.0 and MIDI 2.0 resolutions.
//! - [`ump`] — minimal UMP packet framing ([`Packet`] + per-type word counts).
//!
//! All *message* decode/encode is delegated to the [`midi2`] crate's typed
//! wrappers; this crate only handles the file-container and protocol-conversion
//! concerns layered around them. The `midi2` crate is re-exported here so
//! downstream tools can depend on a single version of it.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

pub mod clip;
pub mod scaling;
pub mod ump;

pub use clip::{read_clip, write_clip, ClipError};
pub use ump::Packet;

/// Re-export of the underlying [`midi2`](https://crates.io/crates/midi2) crate
/// that provides the typed UMP message wrappers.
pub use midi2;
