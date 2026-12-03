# Install / uninstall (macOS)

Full documentation is in the [top-level README](../README.md).

## Install

```bash
./install/install.sh
```

The script:

1. Generates a `launchd` LaunchAgent from
   `com.avencores.ag-watch.plist.template` using the actual absolute paths.
2. Loads it with `WatchPaths` on the `language_server` binary and `RunAtLoad`.
3. Runs an initial `kickstart` check.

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

## Uninstall

```bash
./install/uninstall.sh
```

Does not revert the patch itself.
