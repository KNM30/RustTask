# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

RustTask is a lightweight Windows task manager: one native exe, egui on the glow backend, `windows` crate for everything system-side. Windows only; needs the MSVC toolchain and the Windows SDK.

## Commands

    cargo build                       # debug
    cargo build --release             # target/release/rusttask.exe, thin LTO, takes minutes from clean
    cargo clippy --all-targets        # clean; keep it that way
    cargo test
    cargo test table::tests           # one module
    cargo test a_right_click_opens    # one test, by part of its name
    cargo run -- --page performance   # open on a page: names are parsed by Page::parse

- The code is **not** rustfmt-formatted (long lines are deliberate and there is no rustfmt.toml). Don't run `cargo fmt`; it would rewrite every file. Match the surrounding style.
- Only one instance runs: a second launch brings the first forward and exits. Debug builds skip this when `RUSTTASK_MANY` is set. `--replace` waits for the old copy to close (used by "Run as administrator").
- A running exe locks its file, so close RustTask before rebuilding the same profile.
- Tests read the real PC, and some start and end their own child `ping` processes. They need no administrator rights.

## Architecture

`src/sys` is the only code that talks to Windows and exposes plain Rust types. `src/ui` draws them.

**Data flow.** `sys/sampler.rs` runs one background thread that measures once per interval and publishes a complete `Arc<Snapshot>` (processes, perf, services, sessions, per-app usage). `App::frame` in `ui/app.rs` takes the latest snapshot each frame; pages only read `s.snap`. Holding Ctrl freezes it, as in Task Manager. The very first snapshot holds only processes, because loading the performance counters can be slow; check `Snapshot::measured()` before showing totals. Services and sessions refresh every 3 s rather than every sample. New live data belongs in the sampler and `Snapshot`, not in drawing code.

**Actions.** Pages get `&mut Shared` (palette, snapshot, search, settings, dialog, toasts). Anything slow goes through `s.work(|| ...)`, which runs it on a thread, shows its `Outcome` (`Result<String, String>`) as a toast (an empty `Ok` shows nothing) and refreshes the sampler. Use `s.report` for a result already in hand, and set `s.dialog` for confirmations and `s.go` to change page.

**Process identity.** Processes are identified by `ProcKey` (pid + start time), never a bare pid. `sys/actions.rs` checks the start time when opening a process so a reused pid can't hit the wrong program. End processes from the UI via `dialogs::end`, which asks first for processes Windows depends on.

**Processes come from one call.** `sys/process.rs` reads `NtQuerySystemInformation` into hand-written structs whose sizes are asserted at compile time. Names, paths and users are looked up once per process and cached, so don't add per-process handle work to every sample.

**Administrator only.** Per-process network comes from an ETW trace (`sys/netmon.rs`) that starts only when elevated. Otherwise `net_rate` is `None` and `Snapshot::net_known` is false; show "—", not 0.

**Pages.** Each file in `ui/pages` has a `View` with its own state (`settings` is just a function). Adding a page means touching `Page` in `settings.rs`, the `App` struct, the `match` in `App::frame`, and the page-count arithmetic in `App::shortcuts`. All lists use the shared `ui/table.rs`: columns are a `const &[Col]`, and the column's index in that list is what `sort` and the draw closure match on, so inserting a column shifts both.

**Look.** Colours come from `Palette` (dark/light, glass on/off) and icons from `widgets::glyph` (Segoe icon font). Don't hard-code either. The window has no system frame: the title bar, caption buttons and resize edges are drawn in `ui/app.rs`, and the glass is set in `theme::material`.

**UI tests.** `Rig` in the tests of `ui/app.rs` drives the real `App` without a window, feeding in egui events and checking state. It clicks at fixed coordinates (`FIRST_ROW`), so layout changes can break it. Prefer it to synthetic clicks on a real window, which proved unreliable.

## Behaviour to preserve

- The I/O column counts all process reads and writes, not only disk, so it is not named "Disk".
- Startup toggles write the same registry on/off records as Task Manager (`sys/startup.rs`).
- Settings (`settings.txt`) and app history (`history.tsv`) live in `%LOCALAPPDATA%\RustTask`. Unreadable lines are ignored, not fatal.
