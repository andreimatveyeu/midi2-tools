# Changelog

All notable changes to this project are documented here. The format is based on
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres
to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added
- `midi2-core` library: `SMF2CLIP` (MIDI Clip File) read/write, UMP packet
  framing, and the MIDI 2.0 min-center-max resolution scaling.
- `midi2-inspector`: dump a `.midi2` file's UMP stream in a human-readable view
  or as CSV (`--csv`), with high-resolution (16/32-bit) value decoding.
- `midi2-convert`: convert `.mid` ↔ `.midi2` (`from-smf` / `to-smf`), upscaling
  7-bit values to 16/32-bit and back. `from-smf | to-smf` round-trips 7-bit
  values exactly. Tempo is preserved via Flex Data Set Tempo.

[Unreleased]: https://github.com/andreimatveyeu/midi2-tools
