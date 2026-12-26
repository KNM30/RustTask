<img src="assets/icon.svg" width="64" height="64" alt="">

# RustTask

A clean, lightweight task manager for Windows 11, written in Rust. One 6 MB exe, no installer, no web view.

- **Processes**: grouped into apps, background and Windows, with CPU, memory, I/O, network and GPU. End task, efficiency mode, restart Explorer.
- **Performance**: live graphs for CPU (overall or per core, kernel time), memory, disks, network and GPU engines.
- **App history**: CPU time, I/O and network per app, counted while RustTask is open.
- **Startup apps**: Run keys, Startup folders and Store apps. Uses the same on/off records as Task Manager.
- **Users**: sessions and their processes, disconnect, sign out.
- **Details**: 24 columns, priority, affinity, end process tree, memory dumps.
- **Services**: start, stop, restart, jump to the hosting process.

## Build

Needs Rust and the Visual Studio C++ build tools with the Windows SDK.

    cargo build --release
    cargo test

The program is `target/release/rusttask.exe`. `--page performance` opens it on a given page.

## Good to know

- Network use per process, stopping most services and touching other accounts' processes need **Run as administrator** (in the sidebar).
- The I/O column counts everything a process reads and writes, not only the disk, so it can read higher than Task Manager's Disk column.
- Settings and history live in `%LOCALAPPDATA%\RustTask`.

## Layout

`src/sys` talks to Windows and hands over plain Rust types. One background thread samples and publishes a snapshot, so the UI never waits on the system. `src/ui` draws it with [egui](https://github.com/emilk/egui).

The look is inspired by [rustyfiles](https://github.com/gelenmedya/rustyfiles); no code is shared.
