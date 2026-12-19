# Ads and trackers

CEF filters page-associated network requests. Changing the site exception reloads the page. Changing the global switch affects subsequent requests on open pages.

## Sub-features

Global filtering, exact origin exceptions, live requests and warm starts.

## How to get to it (user POV)

Press Ctrl+, for Settings and privacy. Use **Block ads and trackers** and **Block on this site** on a loaded web page.

## Driving it with canopy-verify

Preconditions: Run `desktop/check-settings` for the automated two-origin test and warm restart. For a manual run use a fresh Bash shell at the checkout root. Keep it open for the entire test.

```bash
set -e
V=.agents/skills/verify-canopy/scripts/canopy-verify
tmp=$(mktemp -d)
python3 -I desktop/login_fixture.py "$tmp/port" &
fixture=$!
unset CANOPY_RUN
finish_blocking_check() {
  kill "$fixture" 2>/dev/null || true
  wait "$fixture" 2>/dev/null || true
  if [[ -n ${CANOPY_RUN:-} ]]; then "$V" cleanup; fi
  rm -rf "$tmp"
}
trap finish_blocking_check EXIT
for i in {1..100}; do [[ -s "$tmp/port" ]] && break; sleep .05; done
read -r port other < "$tmp/port"
export CANOPY_BLOCKLISTS="http://127.0.0.1:$port/list.txt"
CANOPY_RUN=$("$V" launch --private --seed empty)
export CANOPY_RUN
"$V" doctor
source <("$V" env)
"$V" open "http://127.0.0.1:$port/privacy"
```

1. Check `$V db "SELECT id,title FROM visits JOIN session ON current_id=id" blocked` for Blocked and `$tmp/port.requests` for control only. Repeat the query with a new name after each change.
2. Run `$V key ctrl+comma` and turn off **Block on this site**. Settings closes as the page reloads. Expect the title Allowed and a tracker request.
3. Run `$V open "http://127.0.0.1:$other/privacy"`. Expect Blocked on the other port.
4. Press Ctrl+, again and turn off **Block ads and trackers**. Settings stays open. Press Escape and click **Try again**. Expect Allowed live on the same visit. Run `$V shot allowed-live` and `cp "$tmp/port.requests" "$EVIDENCE/requests.txt"`. Exit the shell to stop both servers and clean up.

## Gotchas

The harness starts with empty lists unless you export the variable. Keep it set across restarts. Cosmetic hiding belongs to WebKitGTK. Use `desktop/check-filter` for concurrent CEF requests and `blocking_smoke` for GTK.
