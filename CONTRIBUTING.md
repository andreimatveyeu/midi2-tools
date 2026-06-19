# Contributing

Thanks for your interest in midi2-tools! Contributions are welcome.

## Development

```sh
cargo build
cargo test
```

Before opening a pull request, please make sure the same checks CI runs pass
locally:

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets   # treated as -D warnings in CI
cargo test --workspace
```

## Guidelines

- Keep each tool small and focused — "do one thing well". New functionality that
  doesn't fit the inspector or converter is usually a new crate under `crates/`.
- Message decode/encode should go through the [`midi2`](https://crates.io/crates/midi2)
  crate rather than hand-rolled bit-twiddling. `midi2-core` only owns what `midi2`
  doesn't: the `SMF2CLIP` file container, UMP framing, and resolution scaling.
- Add unit tests for new behaviour. Round-trip tests (`from-smf | to-smf`) are the
  most valuable for the converter.
- Cross-check format/behaviour against the references in the README when in doubt.

## Licensing

By contributing, you agree that your contributions will be dual-licensed under
the MIT and Apache-2.0 licenses, matching the rest of the project.
