#!/usr/bin/env bash
# Install the pit wall auto-open (#71) on the game PC; run by deploy/install.sh as
#   install.sh <laptrace source dir> <systemd user unit dir>
# Idempotent. What it changes:
#   ~/.config/kwinrulesrc     the [laptrace-pitwall] rule (replaced whole) and
#                             its name in [General] Order; backed up first to
#                             kwinrulesrc.laptrace-<time>.bak, only if changed
#   <unit dir>/laptrace-pitwall.service, enabled and started (restarted when
#                             the watcher script changed)
# Nothing else: the browser profile (~/.local/share/laptrace-pitwall) is made
# by the watcher the first time it opens the pit wall.
# PITWALL_OUTPUT picks the monitor (default DP-4; deploy/deploy.env sets it).
set -euo pipefail

SRC=$1
UNIT_DIR=$2
HERE="$SRC/deploy/pitwall-launcher"
OUTPUT=${PITWALL_OUTPUT:-DP-4}
RULES="${XDG_CONFIG_HOME:-$HOME/.config}/kwinrulesrc"
GROUP=laptrace-pitwall
UNIT=laptrace-pitwall.service

# Over ssh there is no session environment; borrow the Plasma session's.
if [[ -z ${WAYLAND_DISPLAY:-} ]]; then
  while IFS='=' read -r k v; do
    case $k in WAYLAND_DISPLAY | DBUS_SESSION_BUS_ADDRESS | XDG_RUNTIME_DIR) export "$k=$v" ;; esac
  done < <(systemctl --user show-environment 2>/dev/null || true)
fi

# Top-left of the pit wall monitor in KWin's (logical) coordinates.
pos=$(kscreen-doctor -j 2>/dev/null | jq -r --arg o "$OUTPUT" '.outputs[] | select(.name == $o and .enabled) | "\(.pos.x),\(.pos.y)"' 2>/dev/null || true)
if [[ -z $pos ]]; then
  pos=564,0
  echo "   $OUTPUT not found by kscreen-doctor: pit wall rule uses $pos"
fi

rule=$(grep -v '^#' "$HERE/kwinrule.ini" | sed "s/@POSITION@/$pos/")

# The current file with our group removed and our name added to Order once.
merged() {
  awk -v g="$GROUP" '
    /^\[/ { skip = ($0 == "[" g "]") }
    skip { next }
    /^Order=/ && in_general {
      n = split(substr($0, 7), a, ",")
      out = ""
      for (i = 1; i <= n; i++) if (a[i] != g && a[i] != "") out = out (out == "" ? "" : ",") a[i]
      print "Order=" out (out == "" ? "" : ",") g
      ordered = 1
      next
    }
    /^\[General\]$/ { in_general = 1; had_general = 1; print; next }
    /^\[/ { if (in_general && !ordered) { print "Order=" g; ordered = 1 } in_general = 0 }
    { print }
    END {
      if (in_general && !ordered) print "Order=" g
      if (!had_general) print "\n[General]\nOrder=" g
    }
  ' "$1" | awk 'NF { if (blank && seen) print ""; print; blank = 0; seen = 1; next } { blank = 1 }' # one blank between, none at the end
  printf '\n%s\n' "$rule"
}

echo "== pit wall auto-open (laptrace-pitwall)"
touch "$RULES"
new=$(mktemp)
merged "$RULES" >"$new"
if cmp -s "$new" "$RULES"; then
  echo "   unchanged: $RULES [$GROUP]"
  rm -f "$new"
else
  backup="$RULES.laptrace-$(date +%Y%m%d-%H%M%S).bak"
  cp -p "$RULES" "$backup"
  mv -f "$new" "$RULES"
  echo "   updated: $RULES [$GROUP] at $pos on $OUTPUT (backup $backup)"
  qdbus6 org.kde.KWin /KWin reconfigure >/dev/null 2>&1 || echo "   KWin not reachable: the rule applies at next login"
fi

mkdir -p "$UNIT_DIR"
unit_changed=0
if ! cmp -s "$HERE/$UNIT" "$UNIT_DIR/$UNIT"; then
  cp "$HERE/$UNIT" "$UNIT_DIR/$UNIT.new" && mv -f "$UNIT_DIR/$UNIT.new" "$UNIT_DIR/$UNIT"
  systemctl --user daemon-reload
  unit_changed=1
  echo "   installed: $UNIT_DIR/$UNIT"
fi
sum=$(cat "$HERE/pitwall-launcher.sh" "$HERE/$UNIT" | sha1sum | cut -d' ' -f1)
state="$HOME/.local/share/laptrace-pitwall"
mkdir -p "$state"
if ! systemctl --user is-enabled --quiet "$UNIT" 2>/dev/null; then
  systemctl --user enable --now "$UNIT"
  echo "   enabled $UNIT"
elif [[ $unit_changed == 1 || "$(cat "$state/.watcher.sha1" 2>/dev/null)" != "$sum" ]] || ! systemctl --user is-active --quiet "$UNIT"; then
  # The browser runs in its own scope: an open pit wall stays open.
  systemctl --user restart "$UNIT"
  echo "   restarted $UNIT"
else
  echo "   unchanged: $UNIT"
fi
echo "$sum" >"$state/.watcher.sha1"
