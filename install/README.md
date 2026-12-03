# Install / uninstall (macOS)

Full documentation is in the [top-level README](../README.md).

## Interactive installer

```bash
./install/install.sh
```

Opens a minimal TUI menu (pure bash, no external dependencies). Navigate with
`↑`/`↓` + `Enter`, or press `q` to quit.

Menu:

- **Show status** — patch + watcher status.
- **Install patch** — apply the region-bypass patch to `language_server`
  (idempotent).
- **Install watcher** — set up the `launchd` agent (`WatchPaths`) that keeps the
  patch alive across auto-updates.
- **Install both** — patch + watcher.
- **Remove patch** — restore the original binary (stops the watcher first, so it
  doesn't immediately re-patch).
- **Remove watcher** — unload + delete the `launchd` agent.
- **Remove everything** — watcher + patch.
- **Exit**.

## Non-interactive (scripted)

```bash
./install/install.sh status
./install/install.sh patch
./install/install.sh watch
./install/install.sh all
./install/install.sh revert
./install/install.sh unwatch
./install/install.sh clean
```

Environment overrides:

```bash
AG_WATCH_APP="/Applications/Antigravity IDE.app"   # target app (default Antigravity 2.0)
AG_WATCH_LOG="/tmp/ag-watch.log"                   # log path
```

## ⚠️ macOS TCC

A background `launchd` process cannot write inside `/Applications/*.app` due to
TCC ("App Management" / `com.apple.provenance`). To make re-patching fully
silent, grant the binary Full Disk Access once:

> **System Settings → Privacy & Security → Full Disk Access**
> → add `…/ag-watch/bin/ag-watch`

## Verify

```bash
launchctl list com.avencores.ag-watch
tail -f ~/Library/Logs/ag-watch.log
```
