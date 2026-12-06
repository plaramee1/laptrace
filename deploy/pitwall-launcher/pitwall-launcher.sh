#!/usr/bin/env bash
# Pit wall auto-open (#71), run by laptrace-pitwall.service on the game PC.
#
# Polls the laptrace server. When the game connects, opens the pit wall
# (/#/pitwall) in a Chromium app window with its own profile, which the KWin
# rule "laptrace-pitwall" puts full screen on the monitor above the TV. When
# the game has been gone for over a minute, closes it again, unless the
# setting says to leave it open. Settings: GET/PUT /api/pitwall-launcher
#   {"enabled": true, "on_disconnect": "close" | "leave"}
#
# A window closed by hand stays closed until the game next connects after a
# break of over a minute. While the RL driver or its night training drives
# (the settings' "rl_driving", #357) it does not open: it would take the
# game's focus and end the drive; it opens once the drive is over if the game
# is still connected. The browser runs in its own systemd scope, so
# restarting this watcher (deploy) leaves an open pit wall alone.
#
#   pitwall-launcher.sh           watch (the service)
#   pitwall-launcher.sh --test    run the decision table checks and exit
set -uo pipefail

SERVER=${LAPTRACE_URL:-http://localhost:8420}
PROFILE=${PITWALL_PROFILE_DIR:-$HOME/.local/share/laptrace-pitwall/chromium}
POLL_S=${PITWALL_POLL_S:-3}
GRACE_S=${PITWALL_GRACE_S:-60}
SCOPE=laptrace-pitwall-browser
# The profile folder name sets the Wayland app id (chrome-localhost__-PitWall)
# that the KWin rule matches; keep the two in step.
PROFILE_NAME=PitWall

# What to do now: prints open, close or none.
#   decide <enabled> <on_disconnect> <connected> <running> <opened> <gone_s> [<driving>]
# enabled/connected/running/opened/driving are 1 or 0; opened = already opened
# for this visit of the game; gone_s = seconds since the game was last
# connected; driving = the RL driver is driving (never open over it).
decide() {
  local enabled=$1 on_disconnect=$2 connected=$3 running=$4 opened=$5 gone_s=$6 driving=${7:-0}
  if [[ $connected == 1 ]]; then
    if [[ $enabled == 1 && $running == 0 && $opened == 0 && $driving == 0 ]]; then
      echo open
      return
    fi
  elif [[ $running == 1 && $on_disconnect == close && $gone_s -gt $GRACE_S ]]; then
    echo close
    return
  fi
  echo none
}

self_test() {
  local fails=0
  t() {
    local want=$1 got
    shift
    got=$(decide "$@")
    if [[ $got != "$want" ]]; then
      echo "FAIL decide $*: got $got, want $want" >&2
      fails=$((fails + 1))
    fi
  }
  t open 1 close 1 0 0 0      # game connects: open
  t none 0 close 1 0 0 0      # turned off: do nothing
  t none 1 close 1 1 1 0      # already open
  t none 1 close 1 0 1 0      # closed by hand this visit: stay closed
  t none 1 close 0 1 1 30     # short drop (session change): keep it
  t close 1 close 0 1 1 61    # gone over a minute: close
  t none 1 leave 0 1 1 600    # setting says leave it
  t close 0 close 0 1 1 61    # turned off later: still tidy up our window
  t none 1 close 0 0 1 600    # nothing open: nothing to close
  t none 1 close 1 0 0 0 1    # RL driver / night training drives: not over the game
  t open 1 close 1 0 0 0 0    # its drive is over, game still connected: open
  t close 1 close 0 1 1 61 1  # still tidies up a window left open
  if [[ $fails == 0 ]]; then echo "pitwall-launcher: decide ok"; fi
  return "$fails"
}

running() {
  pgrep -f -- "--user-data-dir=$PROFILE( |$)" >/dev/null
}

open_pitwall() {
  local browser
  browser=$(command -v chromium || command -v google-chrome-stable || command -v google-chrome) || {
    echo "pitwall-launcher: no chromium or google-chrome found" >&2
    return 1
  }
  mkdir -p "$PROFILE"
  echo "pitwall-launcher: game connected, opening the pit wall"
  # No --use-fake-ui-for-media-stream: Chromium shows an "unsupported
  # command-line flag" banner for it, and push-to-talk records the mic on the
  # server (#92). The browser-mic fallback asks once; this profile remembers it.
  # --password-store=basic: no wallet prompt for a profile that stores nothing.
  systemd-run --user --scope --quiet --collect --unit="$SCOPE-$(date +%s)" -- \
    "$browser" \
    --user-data-dir="$PROFILE" \
    --profile-directory="$PROFILE_NAME" \
    --app="$SERVER/#/pitwall" \
    --no-first-run --no-default-browser-check \
    --hide-crash-restore-bubble \
    --password-store=basic \
    --autoplay-policy=no-user-gesture-required \
    >/dev/null 2>&1 &
  disown
}

close_pitwall() {
  echo "pitwall-launcher: game gone for over ${GRACE_S}s, closing the pit wall"
  pkill -TERM -f -- "--user-data-dir=$PROFILE( |$)"
}

watch() {
  local enabled=1 on_disconnect=close driving=0 opened=0 last_seen=0 now gone s live connected
  echo "pitwall-launcher: watching $SERVER (profile $PROFILE)"
  while true; do
    now=$(date +%s)
    if s=$(curl -fsS --max-time 2 "$SERVER/api/pitwall-launcher" 2>/dev/null); then
      # Keep the last known settings when the server is away.
      enabled=$(jq -r 'if .enabled == false then 0 else 1 end' <<<"$s" 2>/dev/null || echo "$enabled")
      on_disconnect=$(jq -r '.on_disconnect // "close"' <<<"$s" 2>/dev/null || echo "$on_disconnect")
      driving=$(jq -r 'if .rl_driving == true then 1 else 0 end' <<<"$s" 2>/dev/null || echo "$driving")
    fi
    connected=0
    if live=$(curl -fsS --max-time 2 "$SERVER/api/live" 2>/dev/null) && [[ $(jq -r '.connected' <<<"$live" 2>/dev/null) == true ]]; then
      connected=1
      last_seen=$now
    fi
    gone=$((now - last_seen))
    # A new visit of the game once it has been away for longer than the grace.
    if [[ $connected == 0 && $gone -gt $GRACE_S ]]; then opened=0; fi
    local is_running=0
    running && is_running=1
    case $(decide "$enabled" "$on_disconnect" "$connected" "$is_running" "$opened" "$gone" "$driving") in
      open) open_pitwall && opened=1 ;;
      close) close_pitwall ;;
    esac
    # Opened by hand or still open from before the watcher started: counts.
    if [[ $connected == 1 && $is_running == 1 ]]; then opened=1; fi
    sleep "$POLL_S"
  done
}

case ${1:-} in
  --test) self_test ;;
  "") watch ;;
  *)
    sed -n '2,18p' "$0"
    exit 2
    ;;
esac
