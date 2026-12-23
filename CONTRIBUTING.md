# Contributing to FlatCraft

Thanks for helping. FlatCraft keeps old cutting plotters running, and every report from a real machine makes it better.

## Build and test

You need Rust. rustup picks the right version from `rust-toolchain.toml`.

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo deny check
```

CI runs the same checks on macOS, Linux and Windows. A pull request needs a green `ci-passed` check.

A new feature comes with tests for it, and a bug fix comes with a test that fails without the fix. The tests run with `cargo test --workspace`.

No test checks how fast something is, because that fails on a busy computer. A speed test is marked `#[ignore]` with the command that runs it (`cargo test ... -- --ignored`), and what it checks besides speed stays in a test without a clock. A clock may only stop a hang, with a generous limit.

## The clean-room rule

Most open-source plotter drivers are GPL or LGPL. FlatCraft is MPL-2.0, so it can't take code from them.

- Protocol facts are fine from any source: command names, argument order, units, USB IDs, status codes, captured bytes.
- Facts go into [docs/protocol/gpgl.md](docs/protocol/gpgl.md) first, in your own words, with their source and a confidence mark.
- Protocol code is written only from that file. Don't open the source code of GPL or LGPL plotter drivers while you work on FlatCraft code.
- Dependencies must have a permissive or MPL license. `cargo deny check` enforces it.

## Safety rules

A plotter has a blade. These rules are not up for change in a pull request:

- Never send commands that write calibration or firmware settings.
- After a failed or partial write, send nothing more.
- A USB cut started by an agent needs a person's confirmation or their explicit setting.
- The blade offset is corrected in one place only: on the plotter or in FlatCraft.

## Report a plotter

Have a plotter FlatCraft doesn't support yet? Read [Help us support your plotter](docs/plotter-support.md). It tells you how to find the USB ID on macOS, Linux and Windows and which other facts help. Then open an issue with what you have.

## How a new plotter gets added

1. Facts with their sources go into `docs/protocol/` (`gpgl.md`, `driving.md`, or a new file per language such as `hpgl.md`). Research notes go into `docs/protocol/research/`.
2. Test vectors go into `docs/protocol/vectors/`.
3. A preset goes into `crates/flatcraft-device/presets/`, marked untested (`tested = false`).
4. Then the code, written only from those files.
5. A bench check on a real machine, and only then `tested = true`.

## Commits

Plain conventional commits (`feat:`, `fix:`, `docs:` and so on). Keep a pull request to one topic.
