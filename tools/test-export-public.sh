#!/usr/bin/env bash
# Tests tools/export-public.sh (#275) on a small fake dev repo and a fake public
# repo with a local bare remote, all in a temp folder. Runs in the server's
# tests (crates/server/tests/export_public.rs).
set -euo pipefail

here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
t=$(mktemp -d "${TMPDIR:-/tmp}/laptrace-export-test.XXXXXX")
trap 'rm -rf "$t"' EXIT
fail() { echo "FAIL: $*" >&2; exit 1; }
g() { git -c init.defaultBranch=main -c user.name=t -c user.email=t@example.invalid "$@"; }

# ---- fake dev repo
dev="$t/dev"
mkdir -p "$dev/tools/evo-ghost" "$dev/docs" "$dev/web/src"
cp "$here/export-public.sh" "$here/check-public.sh" "$here/test-export-public.sh" "$dev/tools/"
cp "$here/check-public.allow" "$dev/tools/"
cat >"$dev/tools/evo-ghost/README.md" <<'EOF'
# tools/evo-ghost

Read-only helpers for EVO's native ghost files (#207). Findings: [docs/evo-ghost.md](../../docs/evo-ghost.md).

- `ghost_dump.py <file.ghost>` — print a `.ghost` file. Needs only Python 3.
- The rest re-run the disassembly against the game exe:

  ```sh
  $PY xref.py 3270614
  ```

Addresses are for the build of 2026-11-28.
EOF
for f in ghost_dump.py xref.py evodis.py; do echo "print('$f')" >"$dev/tools/evo-ghost/$f"; done
cat >"$dev/web/whatsnew.json" <<'EOF'
{
  "entries": [
    { "date": "2026-12-02", "pr": 213, "title": "Game lock", "try": "#/health" },
    { "date": "2026-12-01", "title": "No PR" }
  ]
}
EOF
cat >"$dev/web/src/whatsnew.ts" <<'EOF'
const REPO = 'https://github.com/plaramee1/laptrace-dev';
EOF
cat >"$dev/docs/a.md" <<'EOF'
# Ghost files (#207)
Windows support is being built (#254, #255, #256): the server.
# RL driver in the real game (#98 phase 2)
Generated on the training PC. Part of #98. Reproduce with run.sh.
drive.py's choice (models.py, #234) uses this run.
At the top of `#/evo/launch` (was `#/evo` until #128).
Past the first preset, since #145).
Since the #128 follow-up the cache holds pictures.
Every 20 ms through #255's winmm reader.
Test laps: #6 (1:00.571), #15 (0:59.354). Same name get "#2".
See [the PR](https://github.com/plaramee1/laptrace-dev/pull/42) and https://github.com/plaramee1/laptrace-dev/blob/main/README.md.
EOF
g -C "$t" init -q dev
g -C "$dev" add -A
g -C "$dev" commit -qm dev
g -C "$dev" config user.name dev-name
g -C "$dev" config user.email dev@example.invalid

# ---- fake public repo: a bare remote and a checkout with one commit
g init -q --bare "$t/remote.git"
g clone -q "$t/remote.git" "$t/public" 2>/dev/null
echo old >"$t/public/stale.txt"
g -C "$t/public" add -A
g -C "$t/public" commit -qm "first"
g -C "$t/public" push -q origin HEAD:main
before=$(git -C "$t/public" rev-parse HEAD)

# ---- dry run
rc=0
out=$(bash "$dev/tools/export-public.sh" "$t/public" --src "$dev" --ref HEAD --date 2026-12-03 --keep 2>&1) || rc=$?
kept=$(sed -n 's/^kept: //p' <<<"$out")
trap 'rm -rf "$t" ${kept:+"$kept"}' EXIT
[[ $rc == 0 ]] || fail "dry run exited $rc: $out"
[[ $(git -C "$t/public" rev-parse HEAD) == "$before" ]] || fail "dry run changed the checkout"
[[ -z $(git -C "$t/public" status --porcelain) ]] || fail "dry run left changes in the checkout"
grep -q 'dry run' <<<"$out" || fail "no dry-run line: $out"
grep -q 'check-public: clean' <<<"$out" || fail "check-public did not run clean: $out"
s="$kept/public"
[[ $(git -C "$s" log -1 --format=%s) == "Sync 2026-12-03" ]] || fail "commit subject: $(git -C "$s" log -1 --format=%s)"
[[ $(git -C "$s" log -1 --format=%ae) == dev@example.invalid ]] || fail "commit email: $(git -C "$s" log -1 --format=%ae)"
[[ ! -e $s/stale.txt ]] || fail "a file gone from dev stayed in the snapshot"
[[ -f $s/tools/evo-ghost/ghost_dump.py ]] || fail "ghost_dump.py dropped"
[[ ! -e $s/tools/evo-ghost/xref.py && ! -e $s/tools/evo-ghost/evodis.py ]] || fail "disassembly scripts kept"
grep -q 'xref\|The rest\|Addresses' "$s/tools/evo-ghost/README.md" && fail "evo-ghost README not trimmed"
grep -q 'Read-only helper for' "$s/tools/evo-ghost/README.md" || fail "evo-ghost README first line"
head -2 "$s/web/whatsnew.json" | grep -q '^  "prLinks": false,$' || fail "whatsnew.json has no prLinks: false"
grep -q '"pr": 213, "title": "Game lock"' "$s/web/whatsnew.json" || fail "whatsnew.json entry lost"
node -e 'JSON.parse(require("fs").readFileSync(process.argv[1], "utf8"))' "$s/web/whatsnew.json" 2>/dev/null \
  || ! command -v node >/dev/null || fail "whatsnew.json is not valid JSON"
grep -q 'laptrace-dev' "$s/web/src/whatsnew.ts" && fail "dev repo URL left in whatsnew.ts"

cat >"$t/expect.md" <<'EOF'
# Ghost files
Windows support is being built: the server.
# RL driver in the real game (phase 2)
Generated on the training PC. Reproduce with run.sh.
drive.py's choice (models.py) uses this run.
At the top of `#/evo/launch` (was `#/evo`).
Past the first preset).
Since the follow-up the cache holds pictures.
Every 20 ms through the winmm reader.
Test laps: #6 (1:00.571), #15 (0:59.354). Same name get "#2".
See the PR and https://github.com/plaramee1/laptrace/blob/main/README.md.
EOF
diff "$t/expect.md" "$s/docs/a.md" || fail "docs/a.md rewrite"

# ---- a private link the rewrite cannot fix fails the export
echo 'raw: github.com/plaramee1/laptrace/pull/12' >"$dev/docs/c.md"
g -C "$dev" add -A
g -C "$dev" commit -qm "bad link"
if bash "$dev/tools/export-public.sh" "$t/public" --src "$dev" --ref HEAD >/dev/null 2>&1; then
  fail "a private PR link did not fail the export"
fi
g -C "$dev" reset -q --hard HEAD~1

# ---- a personal string fails the export via check-public
printf 'see /%s/someone/x\n' home >"$dev/docs/b.md"   # built at run time: check-public reads this file too
g -C "$dev" add -A
g -C "$dev" commit -qm "personal"
if bash "$dev/tools/export-public.sh" "$t/public" --src "$dev" --ref HEAD >/dev/null 2>&1; then
  fail "check-public did not fail the export"
fi
g -C "$dev" reset -q --hard HEAD~1

# ---- refuses a dirty checkout and a dev-repo origin
echo dirty >"$t/public/dirty.txt"
bash "$dev/tools/export-public.sh" "$t/public" --src "$dev" >/dev/null 2>&1 && fail "dirty checkout accepted"
rm "$t/public/dirty.txt"
g clone -q "$t/remote.git" "$t/devclone" 2>/dev/null
git -C "$t/devclone" remote set-url origin https://github.com/plaramee1/laptrace-dev.git
bash "$dev/tools/export-public.sh" "$t/devclone" --src "$dev" >/dev/null 2>&1 && fail "dev-repo checkout accepted"

# ---- --push commits in the checkout and pushes to its remote
bash "$dev/tools/export-public.sh" "$t/public" --src "$dev" --ref HEAD --date 2026-12-04 --push >/dev/null 2>&1 \
  || fail "--push failed"
[[ $(git -C "$t/remote.git" log -1 --format=%s main) == "Sync 2026-12-04" ]] || fail "--push did not reach the remote"
[[ $(git -C "$t/remote.git" rev-list --count main) == 2 ]] || fail "--push is not one squashed commit"

# ---- nothing to sync the second time
out=$(bash "$dev/tools/export-public.sh" "$t/public" --src "$dev" --ref HEAD 2>&1) || fail "second run: $out"
grep -q 'nothing to sync' <<<"$out" || fail "second run should have nothing to sync: $out"

echo "export-public tests: ok"
