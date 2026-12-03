#!/usr/bin/env bash
# Build the public snapshot of laptrace and commit it to a checkout of the
# public repo as one squashed "Sync <date>" commit (#275).
#
#   tools/export-public.sh <public-checkout> [--push] [--ref REF] [--src DIR] [--date YYYY-MM-DD] [--keep]
#
# Without --push it is a dry run: the checkout is cloned to a temp folder, the
# snapshot is committed there, and the summary is printed; the checkout itself
# is not touched. With --push the commit is made in the checkout and pushed.
#
# What the snapshot changes against `git archive REF` of the dev repo:
#   - drops docs/rig-health.md (the development PC's freeze notes);
#   - drops the EVO exe-disassembly scripts (tools/evo-ghost: only ghost_dump.py
#     and a trimmed README stay);
#   - sets "prLinks": false in web/whatsnew.json (its PR numbers are the dev
#     repo's, so the What's new page shows no PR link);
#   - turns links to dev-repo PRs and issues into their text, and points any
#     other dev-repo URL at the public repo;
#   - drops "(#NNN)"-style references to dev issues from Markdown files;
#   - runs tools/check-public.sh on the result, and fails on any private link left.
set -euo pipefail

usage() { sed -n '2,20p' "$0" | sed 's/^# \{0,1\}//'; exit "${1:-0}"; }

checkout='' push=0 ref=main src='' date='' keep=0
while [[ $# -gt 0 ]]; do
  case $1 in
    -h|--help) usage 0 ;;
    --push) push=1; shift ;;
    --ref) ref=${2:?--ref needs a value}; shift 2 ;;
    --src) src=${2:?--src needs a value}; shift 2 ;;
    --date) date=${2:?--date needs a value}; shift 2 ;;
    --keep) keep=1; shift ;;
    -*) echo "unknown option: $1" >&2; usage 2 ;;
    *) [[ -z $checkout ]] || { echo "one checkout only" >&2; usage 2; }; checkout=$1; shift ;;
  esac
done
[[ -n $checkout ]] || usage 2
src=${src:-"$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"}
date=${date:-"$(date +%Y-%m-%d)"}
[[ $date =~ ^[0-9]{4}-[0-9]{2}-[0-9]{2}$ ]] || { echo "--date must be YYYY-MM-DD" >&2; exit 2; }

DEV_RE='plaramee1/laptrace-dev\b'
PUBLIC_URL='plaramee1/laptrace'

checkout=$(cd "$checkout" && pwd)
git -C "$checkout" rev-parse --is-inside-work-tree >/dev/null 2>&1 \
  || { echo "export-public: $checkout is not a git checkout" >&2; exit 1; }
if git -C "$checkout" remote get-url origin 2>/dev/null | grep -qE 'laptrace-dev'; then
  echo "export-public: $checkout's origin is the dev repo, not the public one" >&2; exit 1
fi
if [[ -n $(git -C "$checkout" status --porcelain) ]]; then
  echo "export-public: $checkout has uncommitted changes; commit or clean them first" >&2; exit 1
fi
commit=$(git -C "$src" rev-parse --verify "$ref^{commit}") \
  || { echo "export-public: no commit '$ref' in $src" >&2; exit 1; }

work=$(mktemp -d "${TMPDIR:-/tmp}/laptrace-export.XXXXXX")
cleanup() { if [[ $keep == 1 ]]; then echo "kept: $work"; else rm -rf "$work"; fi; }
trap cleanup EXIT
snap="$work/snapshot"
mkdir -p "$snap"
git -C "$src" archive "$commit" | tar -x -C "$snap"

# ------------------------------------------------------------------ drops
# The development PC's freeze notes stay private (the docs link to the guide's
# health-log section instead).
rm -f "$snap/docs/rig-health.md"

if [[ -d $snap/tools/evo-ghost ]]; then
  find "$snap/tools/evo-ghost" -mindepth 1 -maxdepth 1 ! -name ghost_dump.py ! -name README.md -exec rm -rf {} +
  if [[ -f $snap/tools/evo-ghost/README.md ]]; then
    # Keep the README up to the ghost_dump.py entry; the rest is about the scripts dropped above.
    perl -0pi -e 's/^- The rest.*\z//ms; s/Read-only helpers/Read-only helper/; s/\n+\z/\n/' "$snap/tools/evo-ghost/README.md"
  fi
fi

# ------------------------------------------------------------------ rewrites

# What's new: PR numbers belong to the dev repo. They stay (they key "seen" and
# the real-driver filter) but "prLinks": false stops the page linking them.
if [[ -f $snap/web/whatsnew.json ]]; then
  perl -0pi -e 's/\A\{\s*(?:"prLinks":\s*\w+,\s*)?/{\n  "prLinks": false,\n  /' "$snap/web/whatsnew.json"
  grep -q '"prLinks": false' "$snap/web/whatsnew.json" \
    || { echo "export-public: could not set prLinks in web/whatsnew.json" >&2; exit 1; }
fi

# The export tool and its test name the dev repo on purpose and are left as they are.
SELF=(! -path "$snap/tools/export-public.sh" ! -path "$snap/tools/test-export-public.sh")

text_files() {
  find "$snap" -type f ! -path '*/node_modules/*' "${SELF[@]}" -print0 | while IFS= read -r -d '' f; do
    # "if", not "&&": a binary last file would end the loop, and with it the script, with status 1.
    if grep -qI '' "$f" 2>/dev/null; then printf '%s\0' "$f"; fi
  done
}

# Dev-repo links: a Markdown link to a PR or issue becomes its text; any other
# mention of the dev repo points at the public repo instead.
text_files | xargs -0 perl -pi -e '
  s{\[([^\]]*)\]\(https?://github\.com/'"$DEV_RE"'/(?:pull|issues)/\d+[^)]*\)}{$1}g;
  s{'"$DEV_RE"'}{'"$PUBLIC_URL"'}g;
'

# "#NNN" references to dev issues in Markdown: they mean nothing on the public
# repo (or point at the wrong issue), so they go. Lap numbers ("#6 (1:00.5)")
# and quoted "#2" are left alone.
find "$snap" -type f -name '*.md' ! -path '*/node_modules/*' -print0 | xargs -0 perl -pi -e '
  my $n = qr/#\d{2,}\b/;
  s/ ?\($n(?:\s*(?:,|\/|and|&)\s*$n)*\)//g;   # "(#254, #255)"
  s/\($n[:,]?\s+/(/g;                          # "(#98 phase 2)" -> "(phase 2)"
  s/\bPart of $n\.\s*//g;                      # "Part of #98."
  s/,\s*$n(?=[.)])//g;                         # "(models.py, #234)"
  s/,?\s+(?:since|until|in) $n//g;             # "until #128", ", since #145"
  s/\bthe $n(?:\x27s)? /the /g;                # "the #128 follow-up"
  s/$n\x27s /the /g;                           # "#255\x27s reader"
'

# ------------------------------------------------------------------ checks

leftover=$(text_files | xargs -0 grep -nIE "$DEV_RE|plaramee1/laptrace/(pull|issues)/[0-9]" || true)
if [[ -n $leftover ]]; then
  echo "export-public: private links left in the snapshot:" >&2; echo "$leftover" >&2; exit 1
fi
refs=$(grep -rnIE '(^|[^[:alnum:]&/#"])#[0-9]{2,}\b' "$snap" --include='*.md' | grep -vE '#[0-9]+ \(' || true)
if [[ -n $refs ]]; then
  echo "export-public: note, \"#NNN\" left in Markdown (reword them in the dev repo if they are issue refs):"
  sed "s|^$snap/|  |" <<<"$refs"
fi
if [[ -f $snap/tools/check-public.sh ]]; then
  bash "$snap/tools/check-public.sh" "$snap" || { echo "export-public: check-public failed on the snapshot" >&2; exit 1; }
fi

# ------------------------------------------------------------------ commit

if [[ $push == 1 ]]; then
  target=$checkout
else
  target="$work/public"
  git clone -q --no-hardlinks "$checkout" "$target"
fi
find "$target" -mindepth 1 -maxdepth 1 ! -name .git -exec rm -rf {} +
(cd "$snap" && tar -cf - .) | tar -xf - -C "$target"
git -C "$target" add -A
short=$(git -C "$src" rev-parse --short "$commit")
echo
echo "== changes against the public repo's $(git -C "$target" rev-parse --abbrev-ref HEAD) =="
if git -C "$target" diff --cached --quiet; then
  echo "nothing to sync: the public repo already matches $ref ($short)"
  exit 0
fi
git -C "$target" diff --cached --stat=120 | tail -n 40
# The dev repo's identity: a fresh clone would fall back to the global one.
git -C "$target" -c user.name="$(git -C "$src" config user.name || echo laptrace)" \
  -c user.email="$(git -C "$src" config user.email || echo laptrace@users.noreply.github.com)" \
  commit -q -m "Sync $date" -m "Snapshot of laptrace at $short, exported by tools/export-public.sh."
echo
git -C "$target" log --oneline -1
if [[ $push == 1 ]]; then
  git -C "$target" push origin HEAD
  echo "pushed."
else
  echo "dry run: nothing pushed and $checkout not changed. Re-run with --push to publish."
fi
