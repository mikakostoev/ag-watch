#!/bin/bash
# Удаление событийного авто-перепатчера (macOS).
set -euo pipefail

echo "=== Остановка и удаление LaunchAgent ==="
launchctl bootout "gui/$(id -u)/com.avencores.ag-watch" 2>/dev/null || echo "не был загружен"
rm -f "$HOME/Library/LaunchAgents/com.avencores.ag-watch.plist"
sudo -n rm -f /Library/LaunchDaemons/com.avencores.ag-watch.plist 2>/dev/null || true

echo "Готово. Патч Antigravity при этом НЕ откатывается — используйте пункт RESTORE→6 в патчере."
