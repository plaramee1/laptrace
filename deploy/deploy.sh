#!/usr/bin/env bash
# Build and install laptrace on the Linux PC that runs the game: ship the
# committed HEAD, build the server, bridge and web, install the bridge exe and
# the CSP app into Assetto Corsa (temp file + mv, never cp over a running exe),
# install the systemd user units (incl. the nightly DB backup timer,
# docs/backup.md), set up the race-engineer voice (laptrace-voice: Kokoro venv +
# user unit) and the pit wall auto-open (KWin rule + laptrace-pitwall unit),
# restart laptrace.service, and print what changed.
#
#   deploy/deploy.sh                 install on this PC
#   deploy/deploy.sh --host gamepc   deploy to another PC over ssh
#   deploy/deploy.sh --dry-run       show what would change; touches nothing
#
# Settings (install folder, Steam library, remote host) come from the
# environment, else deploy/deploy.env or ~/.config/laptrace/deploy.env (not in
# git); see deploy/deploy.env.example. Only committed work is shipped
# (git archive HEAD).
set -euo pipefail

cd "$(git rev-parse --show-toplevel)"

# KEY=value lines from the settings files, without shell expansion: a value
# like $HOME/laptrace is resolved on the target PC, not here. The environment
# wins over the files, the repo's file over the one in ~/.config.
load_settings() {
  local f k v
  for f in deploy/deploy.env "${XDG_CONFIG_HOME:-$HOME/.config}/laptrace/deploy.env"; do
    [[ -f "$f" ]] || continue
    while IFS= read -r line || [[ -n "$line" ]]; do
      [[ "$line" =~ ^[[:space:]]*([A-Z_][A-Z0-9_]*)=(.*)$ ]] || continue
      k=${BASH_REMATCH[1]} v=${BASH_REMATCH[2]}
      v=${v%\"} v=${v#\"} v=${v%\'} v=${v#\'}
      [[ -n "${!k+x}" ]] || printf -v "$k" '%s' "$v"
    done <"$f"
  done
}
load_settings

ORIG_ARGS=("$@")
DRY_RUN=0
HOST=${LAPTRACE_DEPLOY_HOST:-}
while [[ $# -gt 0 ]]; do
  case "$1" in
    --dry-run | -n) DRY_RUN=1 ;;
    --host) HOST=${2:?--host needs a host}; shift ;;
    --local) HOST= ;;
    --even-if-game) ;; # read by deploy/rigbusy-guard.sh (#202)
    -h | --help)
      sed -n '2,17p' "$0"
      exit 0
      ;;
    *)
      echo "unknown argument: $1" >&2
      exit 2
      ;;
  esac
  shift
done

# --- paths on the PC running the game ($HOME resolves there) ------------------
# shellcheck disable=SC2016 # expanded on the target, not here
DIR=${LAPTRACE_DIR:-'$HOME/laptrace'}
# TODO(#254): detect the Steam library (libraryfolders.vdf) when not set.
# shellcheck disable=SC2016
STEAM_LIB=${LAPTRACE_STEAM_LIBRARY:-'$HOME/.local/share/Steam/steamapps'}
AC_ROOT="$STEAM_LIB/common/assettocorsa"
AC_PREFIX="$STEAM_LIB/compatdata/244210/pfx"
BRIDGE_DIR="$AC_PREFIX/drive_c/laptrace"
# AC EVO's bridge folder: installed into only if it exists (set up per README).
EVO_BRIDGE_DIR="$STEAM_LIB/compatdata/3058630/pfx/drive_c/laptrace"
# ACC (805550) and AC Rally (3917090): same, once their prefix exists (started once).
ACC_BRIDGE_DIR="$STEAM_LIB/compatdata/805550/pfx/drive_c/laptrace"
RALLY_BRIDGE_DIR="$STEAM_LIB/compatdata/3917090/pfx/drive_c/laptrace"
CSP_APP_DIR="$AC_ROOT/apps/lua/laptrace"
# shellcheck disable=SC2016
UNIT_DIR='$HOME/.config/systemd/user'
SERVICE=laptrace.service
BACKUP_TIMER=laptrace-backup.timer
# ------------------------------------------------------------------------------

COMMIT=$(git rev-parse HEAD)
if [[ -n "$(git status --porcelain)" ]]; then
  echo "note: uncommitted changes are NOT deployed (only HEAD ${COMMIT:0:7})" >&2
fi
WHERE=${HOST:-this PC}

# Run a shell command line on the target: over ssh, or here.
on_target() {
  if [[ -n "$HOST" ]]; then
    ssh -4 -o ConnectTimeout=8 "$HOST" "$@"
  else
    bash -c "$*"
  fi
}

if [[ -z "$HOST" ]]; then
  here=$(pwd -P)
  target=$(bash -c "cd \"$DIR\" 2>/dev/null && pwd -P" || true)
  if [[ "$target" == "$here" ]]; then
    echo "refused: the install folder ($DIR) is this checkout. Set LAPTRACE_DIR to another folder." >&2
    exit 2
  fi
fi

# The systemd units name the install folder and the Steam library as
# @LAPTRACE_DIR@ and @STEAM_LIBRARY@; $HOME becomes systemd's %h.
unit_path() { local p=${1/#\$HOME/%h}; echo "${p/#\~/%h}"; }
render_unit() { sed -e "s#@LAPTRACE_DIR@#$(unit_path "$DIR")#g" -e "s#@STEAM_LIBRARY@#$(unit_path "$STEAM_LIB")#g"; }

# Refuse while a game runs on the target (#202); --even-if-game overrides.
deploy/rigbusy-guard.sh "$HOST" "$DRY_RUN" "${ORIG_ARGS[@]+"${ORIG_ARGS[@]}"}" || exit 3

# What is deployed now, so the changes can be listed from this checkout's history.
DEPLOYED=$(on_target "cat \"$DIR/.deployed-commit\" 2>/dev/null || true")
echo "== laptrace deploy to $WHERE ($DIR)"
echo "   deployed: ${DEPLOYED:-(unknown)}"
echo "   new:      $COMMIT $(git log -1 --format=%s "$COMMIT")"
if [[ -n "$DEPLOYED" ]] && git cat-file -e "$DEPLOYED^{commit}" 2>/dev/null; then
  if [[ "$DEPLOYED" == "$COMMIT" ]]; then
    echo "   (same commit as deployed; rebuilding anyway)"
  else
    echo "== commits"
    git log --oneline "$DEPLOYED..$COMMIT" | sed 's/^/   /'
    echo "== files"
    git diff --stat "$DEPLOYED" "$COMMIT" | sed 's/^/   /'
    echo "== needs"
    changed=$(git diff --name-only "$DEPLOYED" "$COMMIT")
    grep -qE '^crates/(bridge|proto)/' <<<"$changed" && echo "   bridge rebuilt: takes effect after Content Manager restarts"
    grep -q '^csp-app/' <<<"$changed" && echo "   in-game app changed: takes effect after AC restarts"
    grep -qE '^deploy/.*\.(service|timer)$' <<<"$changed" && echo "   systemd units changed: daemon-reload"
    grep -q '^deploy/laptrace-backup\.' <<<"$changed" && echo "   nightly backup changed: next run 04:30 (now: systemctl --user start laptrace-backup.service)"
    grep -q '^web/' <<<"$changed" && echo "   web rebuilt: reload the pages"
    grep -q '^deploy/pitwall-launcher/' <<<"$changed" && echo "   pit wall auto-open changed: KWin rule re-merged (kwinrulesrc backed up), laptrace-pitwall restarts"
    grep -q '^deploy/laptrace-voice/' <<<"$changed" && echo "   race-engineer voice changed: laptrace-voice restarts (first install downloads ~3 GB; push-to-talk adds faster-whisper + its ~0.5 GB model)"
    true
  fi
fi

if [[ "$DRY_RUN" == 1 ]]; then
  # Compare HEAD's in-game app and units with what is installed (read only).
  echo "== dry run: nothing on $WHERE is changed"
  echo "   would sync HEAD into $DIR and build server, bridge (windows-gnu) and web"
  [[ -n "${LAPTRACE_FEATURES:-}" ]] && echo "   server features: $LAPTRACE_FEATURES"
  echo "   would install $BRIDGE_DIR/laptrace-bridge.exe if the new build differs"
  if on_target "test -d \"$EVO_BRIDGE_DIR\""; then
    echo "   would install $EVO_BRIDGE_DIR/laptrace-bridge.exe if the new build differs (AC EVO)"
  else
    echo "   AC EVO not set up for laptrace ($EVO_BRIDGE_DIR missing): skipped"
  fi
  for pair in "ACC:$ACC_BRIDGE_DIR" "AC Rally:$RALLY_BRIDGE_DIR"; do
    label=${pair%%:*}; dir=${pair#*:}
    if on_target "test -d \"$(dirname "$dir")\""; then
      echo "   would install $dir/laptrace-bridge.exe if the new build differs ($label)"
    else
      echo "   $label has no Proton prefix ($(dirname "$dir") missing): skipped (start the game once)"
    fi
  done
  check() {
    local path=$1 dst=$2 filter=${3:-cat}
    if git show "$COMMIT:$path" | $filter | on_target "cmp -s - \"$dst\""; then
      echo "   unchanged: $dst"
    else
      echo "   would install: $dst"
    fi
  }
  while read -r f; do
    check "$f" "$CSP_APP_DIR/$(basename "$f")"
  done < <(git ls-tree --name-only "$COMMIT" csp-app/laptrace/)
  while read -r f; do
    check "$f" "$UNIT_DIR/$(basename "$f")" render_unit
  done < <(git ls-tree --name-only "$COMMIT" deploy/ | grep -E '\.(service|timer)$')
  echo "   would run: systemctl --user daemon-reload (if a unit changed)"
  echo "   would run: systemctl --user enable --now $BACKUP_TIMER (if not enabled)"
  if on_target "test -x \$HOME/.local/share/laptrace-voice/venv/bin/python"; then
    echo "   voice venv present: would refresh it only if requirements.txt changed"
  else
    echo "   would create the voice venv (~/.local/share/laptrace-voice/venv: Kokoro + torch, ~3 GB download)"
  fi
  echo "   would run: systemctl --user enable --now laptrace-voice.service (or restart it if server.py changed)"
  check deploy/pitwall-launcher/laptrace-pitwall.service "$UNIT_DIR/laptrace-pitwall.service" render_unit
  if on_target "grep -q '^\[laptrace-pitwall\]' \$HOME/.config/kwinrulesrc 2>/dev/null"; then
    echo "   kwinrulesrc has [laptrace-pitwall]: would re-merge it only if it differs (backup first)"
  else
    echo "   would add the KWin rule [laptrace-pitwall] to ~/.config/kwinrulesrc (backup first) and reconfigure KWin"
  fi
  echo "   would run: systemctl --user restart $SERVICE"
  exit 0
fi

STAGE="/tmp/laptrace-deploy-$COMMIT"
echo "== shipping source"
git archive --format=tar "$COMMIT" | on_target "rm -rf $STAGE && mkdir -p $STAGE && tar -x -C $STAGE"

q() { printf '%q' "$1"; }
on_target "COMMIT=$(q "$COMMIT") STAGE=$(q "$STAGE") LAPTRACE_DIR=$(q "$DIR") BRIDGE_DIR=$(q "$BRIDGE_DIR") \
  CSP_APP_DIR=$(q "$CSP_APP_DIR") UNIT_DIR=$(q "$UNIT_DIR") SERVICE=$SERVICE BACKUP_TIMER=$BACKUP_TIMER \
  EVO_BRIDGE_DIR=$(q "$EVO_BRIDGE_DIR") ACC_BRIDGE_DIR=$(q "$ACC_BRIDGE_DIR") RALLY_BRIDGE_DIR=$(q "$RALLY_BRIDGE_DIR") UNIT_LAPTRACE_DIR=$(q "$(unit_path "$DIR")") \
  UNIT_STEAM_LIBRARY=$(q "$(unit_path "$STEAM_LIB")") PITWALL_OUTPUT=$(q "${PITWALL_OUTPUT:-}") \
  LAPTRACE_FEATURES=$(q "${LAPTRACE_FEATURES:-}") bash -s" \
  <deploy/install.sh
