#!/usr/bin/env bash
# Runs every check on one checkout and prints one line per check. Usage: check.sh [CHECKOUT]
set -u
repo=$(git -C "$(dirname "$(readlink -f "$0")")" rev-parse --show-toplevel) || exit 2
cd "${1:-$repo}" || exit 2
source "$repo/scripts/cargo-env.sh" || exit 2
canopy_cargo_env "$PWD" || exit 2
export CANOPY_BLOCKLISTS=
# WebKit leaves one sandbox folder per web process in XDG_RUNTIME_DIR; keep them out of the user's.
# The path must stay short: WebKit binds a socket under it and socket paths stop at 108 characters.
mkdir -p "$HOME/.cache/crt" || exit 2
XDG_RUNTIME_DIR=$(mktemp -d -p "$HOME/.cache/crt" XXXXXX) || exit 2
export XDG_RUNTIME_DIR
trap 'rm -rf "$XDG_RUNTIME_DIR"' EXIT
head=$(git rev-parse --short HEAD); branch=$(git branch --show-current)
echo "== $branch @ $head"
status=0
run() { local label=$1; shift; if out=$("$@" 2>&1); then echo "ok    $label"; else echo "FAIL  $label"; echo "$out" | tail -15; status=1; fi; }
# Some xvfb-run versions sleep three seconds before every suite. Start a fresh
# display per suite and wait for an X11 round trip on the server we own.
smoke() (
  unset WAYLAND_DISPLAY
  export GDK_BACKEND=x11
  local n pid deadline
  for n in {200..299}; do
    [[ ! -e /tmp/.X$n-lock && ! -e /tmp/.X11-unix/X$n ]] || continue
    export DISPLAY=:$n
    Xvfb "$DISPLAY" -nolisten tcp -screen 0 1440x1000x24 >"$XDG_RUNTIME_DIR/xvfb.log" 2>&1 &
    pid=$!
    trap 'kill "$pid" 2>/dev/null || true; wait "$pid" 2>/dev/null || true' EXIT
    deadline=$((SECONDS + 10))
    while kill -0 "$pid" 2>/dev/null; do
      if [[ -S /tmp/.X11-unix/X$n && $(cat "/tmp/.X$n-lock" 2>/dev/null) -eq $pid ]] &&
          xdotool getdisplaygeometry >/dev/null 2>&1; then
        cargo test --locked -p canopy --features gui-smoke --test "$1"
        exit $?
      fi
      if (( SECONDS >= deadline )); then
        echo "Timed out waiting for Xvfb on $DISPLAY"
        cat "$XDG_RUNTIME_DIR/xvfb.log"
        exit 1
      fi
      sleep .02
    done
    trap - EXIT
    wait "$pid" || true
    # Another verifier may have claimed this display between the check and launch.
    if [[ ! -e /tmp/.X$n-lock ]]; then cat "$XDG_RUNTIME_DIR/xvfb.log"; exit 1; fi
  done
  echo "No free X display between :200 and :299"
  exit 1
)
if [ "$#" -gt 1 ]; then
  shift
  for suite in "$@"; do
    run "$suite" smoke "$suite"
  done
  exit "$status"
fi
run "fmt" cargo fmt --check
run "clippy (all targets, gui-smoke)" cargo clippy --locked --all-targets --features gui-smoke -- -D warnings
if out=$(cargo test --locked 2>&1); then echo "ok    unit tests: $(echo "$out" | grep -E '^test result' | awk '{s+=$4} END {print s}') passed"; else echo "FAIL  unit tests"; echo "$out" | tail -20; status=1; fi
for suite in $(grep -oP '(?<=^name = ")[a-z_]+_smoke' Cargo.toml); do
  if out=$(smoke "$suite" 2>&1); then
    echo "ok    $suite: $(echo "$out" | grep -c '^PASS') PASS lines"
  else echo "FAIL  $suite"; echo "$out" | grep -vE 'MESA|DRI3' | tail -15; status=1; fi
done
[ -z "$(git status --short)" ] && echo "ok    worktree clean" || { echo "FAIL  worktree dirty"; status=1; }
exit $status
