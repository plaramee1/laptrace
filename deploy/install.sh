#!/usr/bin/env bash
# The install half of deploy/deploy.sh, run on the PC that runs the game
# (locally, or fed to `ssh <host> bash -s`). Not meant to be run by hand: use
# deploy/deploy.sh, which sets these variables.
#   COMMIT STAGE LAPTRACE_DIR BRIDGE_DIR CSP_APP_DIR UNIT_DIR SERVICE BACKUP_TIMER
#   EVO_BRIDGE_DIR, ACC_BRIDGE_DIR, RALLY_BRIDGE_DIR (optional) UNIT_LAPTRACE_DIR UNIT_STEAM_LIBRARY PITWALL_OUTPUT
#   LAPTRACE_FEATURES (optional: server cargo features)
set -euo pipefail

# Paths may arrive as '$HOME/...' so they resolve on this PC.
home() { echo "${1/#\$HOME/$HOME}"; }
INSTALL_DIR=$(home "$LAPTRACE_DIR")
BRIDGE_DIR=$(home "$BRIDGE_DIR")
CSP_APP_DIR=$(home "$CSP_APP_DIR")
UNIT_DIR=$(home "$UNIT_DIR")
# AC EVO's copy of the bridge (README "AC EVO and ACC"); updated only when that
# folder exists, i.e. once EVO has been set up for laptrace.
EVO_BRIDGE_DIR=$(home "${EVO_BRIDGE_DIR:-}")
# ACC's (805550) and AC Rally's (3917090) copies, in their Proton prefixes
# (deploy.sh derives them from the Steam library). Updated only when the game's
# prefix exists, i.e. it has been started once. Their Steam launch options still
# have to name the bridge: the launcher's ACC and AC Rally tabs show the line to paste.
ACC_BRIDGE_DIR=$(home "${ACC_BRIDGE_DIR:-}")
RALLY_BRIDGE_DIR=$(home "${RALLY_BRIDGE_DIR:-}")
[[ -n "${PITWALL_OUTPUT:-}" ]] && export PITWALL_OUTPUT || unset PITWALL_OUTPUT

CARGO="$HOME/.cargo/bin/cargo"
BRIDGE_EXE=laptrace-bridge.exe
CHANGED=()

# Install $1 as $2 via a temp file in the same folder + mv (rename), so a
# running exe or a loaded script keeps its old inode instead of being
# overwritten in place. Records the target when its content changed.
install_file() {
  local src=$1 dst=$2 mode=${3:-644}
  if [[ -f "$dst" ]] && cmp -s "$src" "$dst"; then
    echo "   unchanged: $dst"
    return
  fi
  CHANGED+=("$dst")
  mkdir -p "$(dirname "$dst")"
  cp "$src" "$dst.new"
  chmod "$mode" "$dst.new"
  mv -f "$dst.new" "$dst"
  echo "   installed: $dst"
}

# The lock files are not in git: keep this PC's, so builds stay on the same versions.
echo "== syncing source into $INSTALL_DIR"
mkdir -p "$INSTALL_DIR"
rsync -a --delete \
  --exclude /target --exclude /web/node_modules --exclude /web/dist \
  --exclude /Cargo.lock --exclude /web/package-lock.json --exclude /.deployed-commit --exclude /.git \
  "$STAGE/" "$INSTALL_DIR/"
rm -rf "$STAGE"
SRC=$INSTALL_DIR
cd "$INSTALL_DIR"
# The units name the install folder and Steam library as placeholders.
for f in deploy/*.service deploy/*.timer deploy/pitwall-launcher/*.service; do
  [[ -e "$f" ]] || continue
  sed -i -e "s#@LAPTRACE_DIR@#$UNIT_LAPTRACE_DIR#g" -e "s#@STEAM_LIBRARY@#$UNIT_STEAM_LIBRARY#g" "$f"
done
echo "== building server"
# LAPTRACE_FEATURES (deploy.env): server cargo features, e.g. real-driver (#259).
if [[ -n "${LAPTRACE_FEATURES:-}" ]]; then
  echo "   server features: $LAPTRACE_FEATURES"
  "$CARGO" build --release -p laptrace-server --features "$LAPTRACE_FEATURES"
else
  "$CARGO" build --release -p laptrace-server
fi
echo "== building bridge"
# No PE timestamp, so an unchanged bridge builds byte-identical and is not
# reinstalled (which would ask for a needless Content Manager restart).
CARGO_TARGET_X86_64_PC_WINDOWS_GNU_RUSTFLAGS="-C link-arg=-Wl,--no-insert-timestamp" \
  "$CARGO" build --release -p laptrace-bridge --target x86_64-pc-windows-gnu
echo "== building web"
(cd web && npm install --no-audit --no-fund && npm run build)

echo "== installing into Assetto Corsa"
install_file "$SRC/target/x86_64-pc-windows-gnu/release/$BRIDGE_EXE" "$BRIDGE_DIR/$BRIDGE_EXE" 755
for f in "$SRC"/csp-app/laptrace/*; do
  install_file "$f" "$CSP_APP_DIR/$(basename "$f")"
done
if [[ -n "$EVO_BRIDGE_DIR" && -d "$EVO_BRIDGE_DIR" ]]; then
  echo "== installing into AC EVO"
  install_file "$SRC/target/x86_64-pc-windows-gnu/release/$BRIDGE_EXE" "$EVO_BRIDGE_DIR/$BRIDGE_EXE" 755
fi

# The prefix (…/pfx) must exist; the laptrace folder inside it is created.
for pair in "ACC:$ACC_BRIDGE_DIR" "AC Rally:$RALLY_BRIDGE_DIR"; do
  label=${pair%%:*}; dir=${pair#*:}
  if [[ -n "$dir" && -d "$(dirname "$dir")" ]]; then
    echo "== installing into $label"
    install_file "$SRC/target/x86_64-pc-windows-gnu/release/$BRIDGE_EXE" "$dir/$BRIDGE_EXE" 755
  elif [[ -n "$dir" ]]; then
    echo "== $label: no prefix at $(dirname "$dir"), skipped (start the game once)"
  fi
done

echo "== installing systemd units"
units_changed=0
for f in "$SRC"/deploy/*.service "$SRC"/deploy/*.timer; do
  [[ -e "$f" ]] || continue
  before=${#CHANGED[@]}
  install_file "$f" "$UNIT_DIR/$(basename "$f")"
  [[ ${#CHANGED[@]} -gt $before ]] && units_changed=1
done
if [[ "$units_changed" == 1 ]]; then
  systemctl --user daemon-reload
fi
if ! systemctl --user is-enabled --quiet "$BACKUP_TIMER" 2>/dev/null; then
  systemctl --user enable --now "$BACKUP_TIMER"
fi

echo "== race-engineer voice (laptrace-voice)"
VOICE_VENV="$HOME/.local/share/laptrace-voice/venv"
bash "$SRC/deploy/laptrace-voice/install.sh" "$VOICE_VENV"
voice_sum=$(cat "$SRC/deploy/laptrace-voice/server.py" "$SRC/deploy/laptrace-voice/requirements.txt" | sha1sum | cut -d' ' -f1)
if ! systemctl --user is-enabled --quiet laptrace-voice.service 2>/dev/null; then
  systemctl --user enable --now laptrace-voice.service
  echo "   enabled laptrace-voice.service"
elif [[ "$(cat "$VOICE_VENV/.server.sha1" 2>/dev/null)" != "$voice_sum" ]] || ! systemctl --user is-active --quiet laptrace-voice.service; then
  systemctl --user restart laptrace-voice.service
  echo "   restarted laptrace-voice.service"
else
  echo "   unchanged: laptrace-voice.service"
fi
echo "$voice_sum" >"$VOICE_VENV/.server.sha1"

# Pit wall auto-open (#71): KWin rule + watcher unit. Not fatal: the server
# deploy must not hinge on the desktop session.
bash "$SRC/deploy/pitwall-launcher/install.sh" "$SRC" "$UNIT_DIR" || echo "!! pit wall auto-open not installed (see above)" >&2

echo "== restarting $SERVICE"
systemctl --user restart "$SERVICE"
echo "$COMMIT" >"$INSTALL_DIR/.deployed-commit"
sleep 2
systemctl --user is-active "$SERVICE" >/dev/null || {
  echo "!! $SERVICE is not running:" >&2
  systemctl --user status "$SERVICE" --no-pager -n 20 >&2 || true
  exit 1
}
# Startup can take a few seconds when the database is migrated or backfilled.
answered=0
for _ in $(seq 1 20); do
  if curl -fsS --max-time 3 http://localhost:8420/api/live >/dev/null; then answered=1; break; fi
  sleep 1
done
if [[ $answered == 1 ]]; then
  echo "   /api/live answers"
else
  echo "!! /api/live did not answer within 20 s" >&2
fi

echo "== summary"
if [[ ${#CHANGED[@]} -eq 0 ]]; then
  echo "   bridge, in-game app and units unchanged"
else
  printf '   changed: %s\n' "${CHANGED[@]}"
  bridge=0 app=0 evo=0 acc=0 rally=0
  for c in "${CHANGED[@]}"; do
    case "$c" in
      "${EVO_BRIDGE_DIR:-/nonexistent}/$BRIDGE_EXE") evo=1 ;;
      "${ACC_BRIDGE_DIR:-/nonexistent}/$BRIDGE_EXE") acc=1 ;;
      "${RALLY_BRIDGE_DIR:-/nonexistent}/$BRIDGE_EXE") rally=1 ;;
      */"$BRIDGE_EXE") bridge=1 ;;
      "$CSP_APP_DIR"/*) app=1 ;;
    esac
  done
  [[ "$bridge" == 1 ]] && echo "   -> the bridge takes effect after Content Manager restarts"
  [[ "$app" == 1 ]] && echo "   -> the in-game app reloads when AC restarts"
  [[ "$acc" == 1 ]] && echo "   -> ACC's bridge takes effect the next time ACC starts (its Steam launch options must name it: Launcher > ACC)"
  [[ "$rally" == 1 ]] && echo "   -> AC Rally's bridge takes effect the next time it starts (launch options: Launcher > AC Rally)"
  [[ "$evo" == 1 ]] && echo "   -> EVO's bridge takes effect the next time AC EVO starts"
  true
fi
