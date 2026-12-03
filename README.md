# ag-watch

Event-driven, energy-efficient auto-repatcher that keeps the **Antigravity 2.0
region-bypass patch** alive across automatic updates.

Antigravity self-updates in the background (`electron-updater`), replacing the
patched `language_server` binary with a fresh one and silently dropping the
region unlock. `ag-watch` detects that **by the fact of the update, not on a
timer**, and re-applies the patch automatically.

<p align="center">
  <img alt="Rust" src="https://img.shields.io/badge/Rust-1.98+-3670A0?logo=rust&logoColor=white">
  <img alt="macOS" src="https://img.shields.io/badge/macOS-arm64%20%2F%20x86--64-000000?logo=apple">
  <img alt="License" src="https://img.shields.io/badge/license-MIT-blue">
</p>

## How it works

1. `launchd` watches the binary via `WatchPaths` (kernel FSEvents).
2. When the binary changes (an update landed), `launchd` runs `ag-watch`.
3. `ag-watch` checks whether the binary is still patched (idempotent):
   - already patched → does nothing;
   - unpatched → re-applies the exact machine-code patch (`arm64` + `x86-64`),
     backs up the original, re-signs the `.app` ad-hoc;
   - unknown signature → skips and logs `UNSUPPORTED`.
4. Exits immediately (`once` mode) — so between updates there is **no resident
   process**, **0% CPU**, and **~0 B RAM**.

> The patch itself is applied by the open-source
> [Open AG Patcher](https://github.com/AvenCores/open-antigravity-patcher).
> This repository only keeps that patch alive across updates.

## Why Rust / energy efficiency

| Metric | Python (naive) | `ag-watch` (Rust) |
|---|---|---|
| Binary | interpreter + venv (~90 MB) | single native **~330 KB** |
| RAM idle | tens of MB | **~0 B** (`once` mode) |
| RAM peak | 200+ MB (reads whole binary) | **~1.7 MB** (`mmap`) |
| CPU idle | depends on loop | **0.0%** (no polling) |
| Startup | ~100 ms | **<1 ms** |

Key techniques:
- **`mmap`** — the ~200 MB binary is never fully loaded into RAM.
- **`kqueue` (`EVFILT_VNODE`)** in daemon mode — the kernel wakes the process
  only when the file actually changes (more efficient than polling or
  `WatchPaths`).
- Zero runtime dependencies (only `libc` from the standard ecosystem).

## Build

Requires Rust 1.98+ (no external crates beyond `libc`).

```bash
cargo build --release
cp target/release/ag-watch bin/ag-watch
```

## Install (macOS)

A single interactive installer handles everything — install the patch, install
the watcher, check status, or remove it all:

```bash
./install/install.sh
```

It opens a minimal TUI menu (pure bash, no external libraries): navigate with
`↑`/`↓` + `Enter`, or press the listed option.

Non-interactive / scripted usage:

```bash
./install/install.sh status     # show patch + watcher status
./install/install.sh patch      # install the patch only
./install/install.sh watch      # install the watcher only
./install/install.sh all        # patch + watcher
./install/install.sh revert     # remove the patch (restore original)
./install/install.sh unwatch    # remove the watcher
./install/install.sh clean      # remove everything
```

Customize the target app / log path:

```bash
AG_WATCH_APP="/Applications/Antigravity IDE.app" ./install/install.sh
```

## ⚠️ macOS TCC note

On macOS Sequoia+, a background `launchd` process **cannot write** inside
`/Applications/*.app` (the `com.apple.provenance` attribute + TCC "App
Management" protection). This cannot be bypassed with `root` or a LaunchDaemon —
verified experimentally.

To make re-patching **fully silent**, grant Full Disk Access once:

> **System Settings → Privacy & Security → Full Disk Access**
> → add `…/ag-watch/bin/ag-watch`

Without it, `ag-watch` still detects updates event-driven, but the actual write
needs a TCC-authorized context.

## Usage

The installer is the primary interface (see above). The binary can also be used
directly:

```bash
# one-shot modes (used by install.sh)
bin/ag-watch <path> apply      # apply patch if unpatched
bin/ag-watch <path> revert     # restore original from backup
bin/ag-watch <path> status     # report PATCHED / UNPATCHED / UNKNOWN
bin/ag-watch <path> once       # check + patch + exit

# daemon: patch, then block in kqueue until the file changes (0% CPU idle)
bin/ag-watch [<path>]
```

## Verify

```bash
launchctl list com.avencores.ag-watch       # agent status
tail -f ~/Library/Logs/ag-watch.log         # live log
```

Simulate an update:

```bash
L=/Applications/Antigravity.app/Contents/Resources/bin/language_server
cp "$L.agybak" "$L"
tail ~/Library/Logs/ag-watch.log   # expect a "PATCHED OK" line
```

## Uninstall

```bash
./install/uninstall.sh
```

> Uninstalling the watcher does **not** revert the applied patch — use the
> Open AG Patcher (RESTORE → 6) for that.

## Project layout

```
rust-watch/                    # Rust source & Cargo config
  src/main.rs                  # signatures, patch, mmap, kqueue
bin/ag-watch                   # built binary
install/
  install.sh                   # interactive TUI installer (patch/watcher/remove)
  com.avencores.ag-watch.plist.template
  uninstall.sh
  README.md
```

## License

MIT — see [LICENSE](LICENSE).

## Disclaimer

This tool only maintains a *local* patch that removes regional restrictions. It
does **not** provide a Google account license, subscription, or quota. Errors
such as `HTTP 403 SUBSCRIPTION_REQUIRED`, `HTTP 500`, or `HTTP 429` are
account-side issues unrelated to this patch.
