#!/usr/bin/env bash
# juice-vodka: start the title with the tested settings.
# usage: juice/play.sh [series-s|series-x] [title folder]   (default series-s)
set -euo pipefail
. "$(dirname -- "${BASH_SOURCE[0]}")/common.sh"
juice_setup "${1:-series-s}" "${2:-}"
exec bash "$root/linux/run.sh" "$JUICE_TITLE" -- --console "$JUICE_CONSOLE"
