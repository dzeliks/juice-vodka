#!/usr/bin/env bash
# juice-vodka: the city sweep, a scripted camera flight through downtown (route from xmem), then frame stats.
# usage: juice/sweep.sh <series-s|series-x> [citysweep|streets|tour|spin]   (only citysweep was tested)
# needs mangohud for the frame log. runs on a copy of your saves, at a 30 fps lock like the readme numbers.
set -euo pipefail
[[ $# -ge 1 ]] || { sed -n 3,4p "$0" | cut -c3-; exit 2; }
. "$(dirname -- "${BASH_SOURCE[0]}")/common.sh"
juice_setup "$1" "${JUICE_TITLE:-}"
route=${2:-citysweep}
case $route in citysweep|streets|tour|spin) ;; *) juice_die "unknown route $route" ;; esac
command -v mangohud >/dev/null || juice_die 'install mangohud: the stats come from its frame log'

# a copy of the save folder, made once: the flight never touches the real one
sweep_data=$JUICE_HOME/sweep-data
if [[ ! -d $sweep_data ]]; then
    mkdir -p "$LARP_LINUX_DATA"
    # -L: a linked save folder is copied, never written through
    cp -aL --reflink=auto "$LARP_LINUX_DATA" "$sweep_data"
fi
export LARP_LINUX_DATA=$sweep_data

out=$JUICE_HOME/results/$route-$JUICE_CONSOLE-$(date +%Y%m%d-%H%M%S)
mkdir -p "$out"
winpath() { local p=${1//\//\\}; printf 'Z:%s' "$p"; }
export VICTORY_BENCH_ROUTE=$route
export LARP_INPUT_SCRIPT=$(winpath "$here/sweep-input.txt")   # title screen: continue
export LARP_FRAME_RATE=${JUICE_SWEEP_FPS:-30}
export MANGOHUD=1 MANGOHUD_CONFIG="alpha=0,background_alpha=0,fps_only,log_interval=0,autostart_log=1,log_duration=900,output_folder=$out"

echo "juice: $route on $JUICE_CONSOLE, log in $out"
setsid bash "$root/linux/run.sh" "$JUICE_TITLE" -- --console "$JUICE_CONSOLE" > "$out/run.log" 2>&1 < /dev/null &
pid=$!
stop() {
    kill -TERM -- -"$pid" 2>/dev/null || true; sleep 4
    local ws=wineserver
    [[ -n ${PROTONPATH:-} && -x $PROTONPATH/files/bin/wineserver ]] && ws=$PROTONPATH/files/bin/wineserver
    WINEPREFIX=$WINEPREFIX "$ws" -k 2>/dev/null || true
}
trap stop INT TERM

# the flight starts once the game is in the world; at most 12 minutes
end=timeout
for _ in $(seq 1 144); do
    sleep 5
    plain=$(sed 's/\x1b\[[0-9;]*m//g' "$out/run.log")
    if grep -q "bench route: $route: completed" <<< "$plain"; then end=completed; sleep 3; break; fi
    if grep -q 'bench route: stopped\|bench route: off' <<< "$plain"; then end=stopped; break; fi
    kill -0 "$pid" 2>/dev/null || { end=exited; break; }
done
stop
echo "juice: $end"
python3 "$here/frames.py" "$out" "$route"
