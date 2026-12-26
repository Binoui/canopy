#!/usr/bin/env bash
set -u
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
        "$1"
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
smoke "$1"
