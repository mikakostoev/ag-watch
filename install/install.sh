#!/bin/bash
#
# ag-watch — интерактивный мастер установки/удаления (единый entry point).
#
#   * ставит ПАТЧ Antigravity 2.0 (если ещё не стоит);
#   * ставит WATCHER (launchd-агент, который держит патч живым при обновлениях);
#   * всё можно УДАЛИТЬ (watcher + откат патча);
#   * показывает СТАТУС.
#
# Максимально простой TUI на чистом bash: без внешних библиотек, без Python,
# без Node. Только стандартные утилиты macOS (`stty`, `plutil`, `launchctl`,
# ANSI-цвета) и собранный Rust-бинарь `bin/ag-watch`.
#
set -euo pipefail

# ---------------------------------------------------------------------------
# Настройки
# ---------------------------------------------------------------------------
REPO_DIR="$(cd "$(dirname "$0")/.." && pwd)"
BIN="$REPO_DIR/bin/ag-watch"
APP="${AG_WATCH_APP:-/Applications/Antigravity.app}"
LOG="${AG_WATCH_LOG:-$HOME/Library/Logs/ag-watch.log}"
PLIST_TPL="$REPO_DIR/install/com.avencores.ag-watch.plist.template"
PLIST_DST="$HOME/Library/LaunchAgents/com.avencores.ag-watch.plist"
LABEL="com.avencores.ag-watch"
TARGET="$APP/Contents/Resources/bin/language_server"

# ANSI
RESET=$'\033[0m';  BOLD=$'\033[1m'; DIM=$'\033[2m'
RED=$'\033[31m';   GREEN=$'\033[32m'; YELLOW=$'\033[33m'
BLUE=$'\033[34m';  MAGENTA=$'\033[35m'; CYAN=$'\033[36m'

# Отключаем цвета, если не терминал
if [ ! -t 1 ]; then RESET=""; BOLD=""; DIM=""; RED=""; GREEN=""; YELLOW=""; BLUE=""; MAGENTA=""; CYAN=""; fi

# ---------------------------------------------------------------------------
# Утилиты
# ---------------------------------------------------------------------------

# Печать с подсветкой выделенного пункта
item() { # $1 = index, $2 = label, $3 = selected index
  if [ "$1" = "$3" ]; then
    printf '  %s%s❯ %s%s\n' "$CYAN" "$BOLD" "$2" "$RESET"
  else
    printf '  %s❯ %s%s\n' "$DIM" "$2" "$RESET"
  fi
}

banner() {
  clear 2>/dev/null || true
  printf '%s%s\n' "$BOLD"            "  ╔══════════════════════════════════════╗"
  printf '%s%s\n' "$BOLD"            "  ║   ${CYAN}ag-watch${BOLD} — Antigravity 2.0 patch ║"
  printf '%s%s\n' "$BOLD"            "  ║   ${DIM}patch + auto-repatcher${BOLD}          ║"
  printf '%s%s\n' "$BOLD"            "  ╚══════════════════════════════════════╝"
  printf '\n'
}

# Статус-строки
patch_status() {
  local out
  out=$("$BIN" "$APP" status 2>/dev/null | sed 's/.*status: //')
  case "$out" in
    *UNPATCHED*) printf '%s● UNPATCHED%s' "$YELLOW" "$RESET" ;;
    *PATCHED*)   printf '%s● PATCHED%s'   "$GREEN" "$RESET" ;;
    *)           printf '%s● UNKNOWN%s'   "$RED" "$RESET" ;;
  esac
}

watcher_status() {
  if launchctl list "$LABEL" >/dev/null 2>&1; then
    printf '%s● INSTALLED%s' "$GREEN" "$RESET"
  else
    printf '%s● NOT INSTALLED%s' "$DIM" "$RESET"
  fi
}

info() { printf '%s%s%s\n' "$CYAN" "$1" "$RESET"; }
ok()   { printf '%s✓ %s%s\n' "$GREEN" "$1" "$RESET"; }
warn() { printf '%s! %s%s\n' "$YELLOW" "$1" "$RESET"; }
fail() { printf '%s✗ %s%s\n' "$RED" "$1" "$RESET"; }

pause() {
  [ "${INTERACTIVE:-1}" = "0" ] && return
  printf '\n%sНажмите Enter чтобы продолжить…%s' "$DIM" "$RESET"
  read -r _
}

# ---------------------------------------------------------------------------
# Действия
# ---------------------------------------------------------------------------

do_status() {
  banner
  info "Antigravity 2.0 ($APP)"
  printf '  Патч:   '; patch_status; printf '\n'
  printf '  Watcher:'; watcher_status; printf '\n'
  printf '  Бинарь: %s%s%s\n' "$DIM" "$TARGET" "$RESET"
  printf '  Лог:    %s%s%s\n' "$DIM" "$LOG" "$RESET"
  pause
}

do_apply_patch() {
  banner
  info "Применение патча…"
  if [ ! -f "$TARGET" ]; then
    fail "Не найден $TARGET"
    warn "Установите Antigravity 2.0 или задайте AG_WATCH_APP."
    pause; return
  fi
  "$BIN" "$APP" apply
  local rc=$?
  if [ $rc -eq 0 ]; then
    ok "Патч применён (активен)."
  else
    fail "Не удалось применить патч (см. лог выше)."
    warn "Возможно, не хватает прав на запись в /Applications/*.app (macOS TCC)."
    warn "Запустите из терминала с правами, или выдайте Full Disk Access бинарю."
  fi
  pause
}

do_revert_patch() {
  banner
  info "Откат патча…"
  # Сначала гасим watcher, иначе он тут же пере-патчит обратно.
  do_uninstall_watcher >/dev/null 2>&1
  "$BIN" "$APP" revert
  local rc=$?
  if [ $rc -eq 0 ]; then
    ok "Патч отменён (восстановлен оригинал)."
  else
    fail "Откат не удался (см. лог)."
  fi
  pause
}

do_install_watcher() {
  banner
  info "Установка watcher (launchd)…"
  if [ ! -x "$BIN" ]; then
    fail "Бинарь не найден: $BIN"
    warn "Соберите: cd rust-watch && cargo build --release"
    pause; return
  fi
  # Генерация plist из шаблона с правильными путями
  sed -e "s|__BIN__|$BIN|g" -e "s|__APP__|$APP|g" -e "s|__LOG__|$LOG|g" \
    "$PLIST_TPL" > "$PLIST_DST"
  plutil -lint "$PLIST_DST" >/dev/null
  launchctl bootout "gui/$(id -u)/$LABEL" 2>/dev/null || true
  mkdir -p "$(dirname "$LOG")"
  launchctl bootstrap "gui/$(id -u)" "$PLIST_DST"
  launchctl enable "gui/$(id -u)/$LABEL"
  launchctl kickstart -k "gui/$(id -u)/$LABEL" 2>/dev/null || true
  ok "Watcher установлен и запущен."
  warn "Чтобы пере-патч был бесшумным, выдайте бинарю Full Disk Access:"
  warn "  Системные настройки → Конфиденциальность → Полный доступ к диску"
  warn "  → добавить: $BIN"
  pause
}

do_uninstall_watcher() {
  banner
  info "Удаление watcher…"
  launchctl bootout "gui/$(id -u)/$LABEL" 2>/dev/null && ok "Watcher остановлен." || warn "Watcher не был загружен."
  rm -f "$PLIST_DST"
  rm -f "$HOME/Library/LaunchAgents/$LABEL.plist"
  ok "Watcher удалён."
  pause
}

do_install_all() {
  do_apply_patch
  do_install_watcher
}

do_remove_all() {
  do_uninstall_watcher
  do_revert_patch
}

# ---------------------------------------------------------------------------
# Меню (стрелки + Enter, либо цифры)
# ---------------------------------------------------------------------------

# Массив пунктов: (метка) — действия ищутся по индексу ниже
MENU=(
  "Показать статус"
  "Поставить патч"
  "Поставить watcher"
  "Поставить всё (патч + watcher)"
  "Убрать патч"
  "Убрать watcher"
  "Убрать всё"
  "Выйти"
)

draw() { # $1 = selected index
  banner
  printf '  %sПатч:   %s\n' "$BOLD" "$(patch_status)"
  printf '  %sWatcher:%s\n\n' "$BOLD" "$(watcher_status)"
  local i
  for i in "${!MENU[@]}"; do
    item "$i" "${MENU[$i]}" "$1"
  done
  printf '\n  %s↑/↓ — выбор, Enter — подтвердить, q — выход%s\n' "$DIM" "$RESET"
}

# Чтение одной клавиши
read_key() {
  local k
  IFS= read -r -s -n1 k
  if [ "$k" = $'\033' ]; then
    IFS= read -r -s -n2 k2
    case "$k2" in
      '[A') printf 'UP' ;;
      '[B') printf 'DOWN' ;;
      *)    printf '%s' "$k$k2" ;;
    esac
  else
    printf '%s' "$k"
  fi
}

run_menu() {
  local sel=0 n=${#MENU[@]}
  local key
  while true; do
    draw "$sel"
    key="$(read_key)"
    case "$key" in
      UP)   sel=$(( (sel - 1 + n) % n )) ;;
      DOWN) sel=$(( (sel + 1) % n )) ;;
      '')   break ;;  # Enter
      q|Q)  sel=$(( n - 1 )); break ;;  # q = выход
      *)    ;;  # игнорируем прочее
    esac
  done
  # Выполняем действие по индексу
  case "$sel" in
    0) do_status ;;
    1) do_apply_patch ;;
    2) do_install_watcher ;;
    3) do_install_all ;;
    4) do_revert_patch ;;
    5) do_uninstall_watcher ;;
    6) do_remove_all ;;
    7) return 1 ;;  # выход
  esac
  return 0
}

# ---------------------------------------------------------------------------
# Точка входа
# ---------------------------------------------------------------------------

# Если передан аргумент — неинтерактивный режим
if [ "$#" -gt 0 ]; then
  export INTERACTIVE=0
  case "$1" in
    status)       do_status; exit 0 ;;
    patch|apply)  do_apply_patch; exit 0 ;;
    revert|remove)do_revert_patch; exit 0 ;;
    watch|install)do_install_watcher; exit 0 ;;
    unwatch)      do_uninstall_watcher; exit 0 ;;
    all)          do_install_all; exit 0 ;;
    clean)        do_remove_all; exit 0 ;;
    help|-h|--help)
      echo "ag-watch install.sh — usage:"
      echo "  ./install.sh            интерактивное меню"
      echo "  ./install.sh status     статус"
      echo "  ./install.sh patch      поставить патч"
      echo "  ./install.sh watch      поставить watcher"
      echo "  ./install.sh all        патч + watcher"
      echo "  ./install.sh revert     убрать патч"
      echo "  ./install.sh unwatch    убрать watcher"
      echo "  ./install.sh clean      убрать всё"
      exit 0 ;;
    *) echo "Неизвестная команда: $1"; exit 1 ;;
  esac
fi

# Интерактивный цикл
while run_menu; do :; done
printf '\n%sДо встречи!%s\n' "$CYAN" "$RESET"
