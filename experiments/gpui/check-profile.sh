#!/usr/bin/env bash
set -euo pipefail
umask 077
cd "$(dirname "$0")/../.."
V=$PWD/.agents/skills/verify-canopy/scripts/canopy-verify
d=$PWD/experiments/gpui
"$d/run" --browser --help >/dev/null
gpui=("$d/target/debug/canopy-gpui" --secret-store file)
CANOPY_RUN=$("$V" launch --private --seed empty --size 1360x860)
export CANOPY_RUN
cleanup() {
    if [[ -n ${pid:-} ]]; then
        kill "$pid" 2>/dev/null || true
        wait "$pid" || true
    fi
    if [[ -n ${web:-} ]]; then kill "$web" || true; wait "$web" || true; fi
    "$V" cleanup
}
trap cleanup EXIT
"$V" doctor
"$V" quit
source "$CANOPY_RUN/run.env"
export DISPLAY="$DISPLAY_NUM" XDG_RUNTIME_DIR="$RUN/rt"
unset WAYLAND_DISPLAY
export XDG_DATA_HOME="$RUN/xdg" XDG_CACHE_HOME="$RUN/cache" XDG_CONFIG_HOME="$RUN/cfg"
mkdir -p "$XDG_DATA_HOME" "$XDG_CONFIG_HOME" "$XDG_CACHE_HOME"
profile="$RUN/gpui"; db="$profile/gpui.sqlite3"; mkdir "$profile"
sql() { sqlite3 -readonly -cmd '.timeout 1500' "$db" "$1"; }
open_window() {
    launch_window --data-dir "$profile" "$@"
}
launch_window() {
    "${gpui[@]}" "$@" >>"$EVIDENCE/gpui.log" 2>&1 & pid=$!
    for _ in {1..160}; do
        if id=$(xdotool search --onlyvisible --name 'Canopy' | head -1) && [[ -n $id ]]; then
            xdotool windowmove "$id" 0 0
            "$V" resize 1280 800
            sleep .65
            return
        fi
        kill -0 "$pid" || break
        sleep .15
    done
    tail -10 "$EVIDENCE/gpui.log"
    exit 1
}
close_window() {
    local previous
    previous=$(grep -c '^CEF shutdown complete' "$EVIDENCE/gpui.log" || true)
    "$V" key ctrl+q
    for _ in {1..120}; do
        if ! kill -0 "$pid" 2>/dev/null; then
            wait "$pid"
            unset pid
            if [[ $(grep -c '^CEF shutdown complete' "$EVIDENCE/gpui.log") -le $previous ]]; then
                tail -n 5 "$EVIDENCE/gpui.log" >&2
                exit 1
            fi
            return
        fi
        sleep .1
    done
    exit 1
}
python3 -I "$d/login_fixture.py" "$RUN/port" & web=$!
for n in {1..100}; do test ! -s "$RUN/port" || break; sleep .05; done
read -r port other < "$RUN/port"
url="http://127.0.0.1:$port"
state(){ sql 'select title from visits join session on current_id=id'; }
expect(){
    for _ in {1..65};do
        if [[ $(state) == "$1" ]]; then
            sleep .55
            [[ $(state) == "$1" ]] || continue
            echo "PASS $1"
            return
        fi
        sleep .15
    done
    "$V" shot failed window
    echo "Expected $1 saw $(state)" >&2; exit 1
}
load(){
    "${gpui[@]}" --data-dir "$profile" "$1"
    for _ in {1..50};do
        [[ $(sql 'select url from visits join session on current_id=id') == "$1" ]] && break
        sleep .12
    done
    [[ $(sql 'select url from visits join session on current_id=id') == "$1" ]]
    expect "$2"
}
