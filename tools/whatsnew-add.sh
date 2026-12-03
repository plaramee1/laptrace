#!/usr/bin/env bash
# Add a merged PR to web/whatsnew.json (the What's new page, #222).
#
#   tools/whatsnew-add.sh <PR> [--line "one plain sentence"] [--try "#/route"] [--title "shorter title"]
#
# Title and date come from the PR (gh pr view); the "(#N)" issue refs are cut
# from the title. Without --line the entry has no line; without --try the
# script guesses nothing and the entry has no Try it link, so pass one.
# Re-running for the same PR replaces its entry. Needs gh and node.
set -euo pipefail

usage() { sed -n '2,10p' "$0" | sed 's/^# \{0,1\}//'; exit "${1:-0}"; }
[[ $# -ge 1 ]] || usage 2
[[ $1 == -h || $1 == --help ]] && usage 0
pr=$1; shift
[[ $pr =~ ^[0-9]+$ ]] || { echo "PR number expected, got '$pr'" >&2; exit 2; }
line='' route='' title=''
while [[ $# -gt 0 ]]; do
  case $1 in
    --line) line=${2-}; shift 2 ;;
    --try) route=${2-}; shift 2 ;;
    --title) title=${2-}; shift 2 ;;
    *) echo "unknown option: $1" >&2; usage 2 ;;
  esac
done
[[ -z $route || $route == '#/'* ]] || { echo "--try must be a hash route like '#/laps'" >&2; exit 2; }

root=$(cd "$(dirname "$0")/.." && pwd)
file="$root/web/whatsnew.json"
info=$(gh pr view "$pr" -R plaramee1/laptrace --json title,mergedAt,state)

PR="$pr" LINE="$line" ROUTE="$route" TITLE="$title" INFO="$info" FILE="$file" node -e '
const fs = require("fs");
const info = JSON.parse(process.env.INFO);
if (info.state !== "MERGED") console.error(`note: PR #${process.env.PR} is ${info.state}, dated today`);
const date = (info.mergedAt || new Date().toISOString()).slice(0, 10);
const title = (process.env.TITLE || info.title).replace(/\s*\(#\d+\)/g, "").trim();
const entry = { date, pr: Number(process.env.PR), title };
if (process.env.LINE) entry.line = process.env.LINE;
if (process.env.ROUTE) entry.try = process.env.ROUTE;
const doc = fs.existsSync(process.env.FILE) ? JSON.parse(fs.readFileSync(process.env.FILE, "utf8")) : { entries: [] };
doc.entries = [entry, ...(doc.entries || []).filter((e) => e.pr !== entry.pr)];
doc.entries.sort((a, b) => b.date.localeCompare(a.date) || (b.pr ?? 0) - (a.pr ?? 0));
const out = "{\n  \"entries\": [\n" + doc.entries.map((e) => "    " + JSON.stringify(e).replace(/^\{/, "{ ").replace(/\}$/, " }").replace(/","/g, "\", \"").replace(/,"/g, ", \"").replace(/":/g, "\": ")).join(",\n") + "\n  ]\n}\n";
fs.writeFileSync(process.env.FILE, out);
console.log(`whatsnew: ${date} #${entry.pr} ${title}${entry.try ? "  → " + entry.try : ""}`);
'
