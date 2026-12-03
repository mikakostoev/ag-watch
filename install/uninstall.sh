#!/bin/bash
# Совместимая обёртка: полное удаление (watcher + патч).
# Основной интерфейс — ./install/install.sh
set -euo pipefail
DIR="$(cd "$(dirname "$0")" && pwd)"
exec "$DIR/install.sh" clean
