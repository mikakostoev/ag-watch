#!/bin/bash
#
# Установщик событийного авто-перепатчера Antigravity 2.0 (macOS, Rust).
#
# Antigravity сам обновляется (electron-updater) и затирает пропатченный бинарь
# language_server. Этот агент реагирует НЕ по таймеру, а по факту изменения
# файла: launchd (WatchPaths/FSEvents) запускает нативный Rust-бинарь ag-watch
# в момент, когда ОС сообщила об изменении бинаря.
#
# Энергоэффективность:
#   * нативный бинарь ~331 KB (без интерпретатора/venv);
#   * режим "once": check+patch и выход -> между обновлениями НЕТ резидентного
#     процесса (0% CPU, 0 Байт RAM в idle);
#   * внутри бинарь использует mmap (не грузит 200 МБ файл в память) и, в
#     daemon-режиме, kqueue для событийного ожидания без опроса.
#
set -euo pipefail

REPO_DIR="$(cd "$(dirname "$0")/.." && pwd)"
BIN="$REPO_DIR/bin/ag-watch"
PLIST_TPL="$REPO_DIR/install/com.avencores.ag-watch.plist.template"
PLIST_DST="$HOME/Library/LaunchAgents/com.avencores.ag-watch.plist"

# Целевое приложение (переопределите при необходимости).
APP="${AG_WATCH_APP:-/Applications/Antigravity.app}"
LOG="${AG_WATCH_LOG:-$HOME/Library/Logs/ag-watch.log}"

echo "=== Проверка бинаря ==="
if [ ! -x "$BIN" ]; then
  echo "Бинарь не найден: $BIN"
  echo "Соберите его:  cd '$REPO_DIR/rust-watch' && cargo build --release"
  echo "               && cp target/release/ag-watch '$REPO_DIR/bin/ag-watch'"
  exit 1
fi
file "$BIN"

echo "=== Генерация plist из шаблона ==="
sed \
  -e "s|__BIN__|$BIN|g" \
  -e "s|__APP__|$APP|g" \
  -e "s|__LOG__|$LOG|g" \
  "$PLIST_TPL" > "$PLIST_DST"
plutil -lint "$PLIST_DST"

echo "=== Остановка старого агента (если был) ==="
launchctl bootout "gui/$(id -u)/com.avencores.ag-watch" 2>/dev/null || true
sudo -n launchctl bootout system/com.avencores.ag-watch 2>/dev/null || true
sudo -n rm -f /Library/LaunchDaemons/com.avencores.ag-watch.plist 2>/dev/null || true

echo "=== Установка LaunchAgent ==="
mkdir -p "$(dirname "$LOG")"

echo "=== Загрузка агента ==="
launchctl bootstrap "gui/$(id -u)" "$PLIST_DST"
launchctl enable "gui/$(id -u)/com.avencores.ag-watch"

echo "=== Триггерная проверка (kickstart) ==="
launchctl kickstart -k "gui/$(id -u)/com.avencores.ag-watch"

echo ""
echo "=== Готово ==="
launchctl list com.avencores.ag-watch 2>/dev/null || true
echo "Лог: $LOG"
echo ""
echo ">>> ПРИМЕЧАНИЕ про macOS TCC:"
echo ">>> фоновый процесс launchd не может писать внутрь /Applications/*.app."
echo ">>> Чтобы пере-патч был бесшумным, выдайте бинарю право записи:"
echo ">>> Системные настройки → Конфиденциальность и безопасность → Полный доступ к диску"
echo ">>> добавьте: $BIN"
