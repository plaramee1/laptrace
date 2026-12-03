#!/usr/bin/env bash
# Fails when the tree holds a personal string: a machine or user name, a home
# path, a hostname, an employer. laptrace is published as open source, so
# everything in it must read the same on anyone's PC.
#
#   tools/check-public.sh          check this checkout
#   tools/check-public.sh <dir>    check another copy (git archive, no .git)
#
# A hit is allowed only when it matches a pattern in tools/check-public.allow
# (game content, the project's own repo URL). Runs in the server's tests
# (crates/server/tests/check_public.rs).
set -euo pipefail

root=${1:-"$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"}
cd "$root"

# Personal strings, case-insensitive extended regexes.
PATTERNS=(
  '\brig\b'                         # the author's PC; say "the PC running the game"
  'patrick|laram[eé]e|plaramee'     # the author's name
  '/home/[a-z0-9_.-]+'              # someone's home folder; use ~ or $HOME
  '/Users/[a-z0-9_.-]+'
  '\b(the|this|my|a|from) mac\b|\bmac'"'"'s\b|macbook'
  'omarchy'                         # a hostname
  'mnt.{1,2}data'                   # the author's Steam library mount
  'laptrace-ci|~/dev/|\$home/dev/'  # the author's own folders
  'flexpay|revaly|devlogik'
  '\.ts\.net\b'
  '@(gmail|outlook|hotmail|icloud|proton)\.'
)

SKIP='^(LICENSE|NOTICE|tools/check-public\.(sh|allow)|.*\.lock|.*package-lock\.json)$'

files() {
  if git rev-parse --is-inside-work-tree >/dev/null 2>&1; then
    git ls-files -z --cached --others --exclude-standard
  else
    find . -type d \( -name .git -o -name target -o -name node_modules -o -name dist \
      -o -name __pycache__ -o -name .venv -o -name venv \) -prune -o -type f -print0
  fi
}

allow=()
if [[ -f tools/check-public.allow ]]; then
  while IFS= read -r line; do
    [[ -z "$line" || "$line" == \#* ]] && continue
    allow+=("$line")
  done <tools/check-public.allow
fi

pattern=$(IFS='|'; echo "${PATTERNS[*]}")

hits=$(
  files | while IFS= read -r -d '' f; do
    f=${f#./}
    [[ -f "$f" ]] && ! [[ "$f" =~ $SKIP ]] || continue
    grep -nHIiE -- "$pattern" "$f" 2>/dev/null || true
  done | while IFS= read -r hit; do
    loc=${hit%%:*}; rest=${hit#*:}; num=${rest%%:*}; text=${rest#*:}
    shopt -s nocasematch
    for a in "${allow[@]+"${allow[@]}"}"; do
      while [[ "$text" =~ $a ]]; do text=${text/"${BASH_REMATCH[0]}"/}; done
    done
    shopt -u nocasematch
    if grep -qiE -- "$pattern" <<<"$text"; then
      echo "$loc:$num: $(grep -oiE -- "$pattern" <<<"$text" | head -1)    ${text:0:160}"
    fi
  done
)

if [[ -n "$hits" ]]; then
  echo "check-public: personal strings found ($(wc -l <<<"$hits" | tr -d " ") lines):" >&2
  echo "$hits" >&2
  echo "Reword them (\"the PC running the game\", \"you\", ~), or add a pattern to tools/check-public.allow if it is game content." >&2
  exit 1
fi
echo "check-public: clean"
