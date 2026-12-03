#!/usr/bin/env bash
# deploy/rigbusy-guard.sh with a fake ssh and a fake /proc (#202).
# Run: bash deploy/test-rigbusy-guard.sh
set -uo pipefail
here=$(cd "$(dirname "$0")" && pwd)
t=$(mktemp -d)
trap 'rm -rf "$t"' EXIT
mkdir -p "$t/bin" "$t/proc"
# The fake ssh drops its options and the host, and runs the command here.
cat >"$t/bin/ssh" <<'S'
#!/usr/bin/env bash
while [[ "$1" == -* ]]; do [[ "$1" == -o ]] && shift; shift; done
shift
exec "$@"
S
chmod +x "$t/bin/ssh"
export PATH="$t/bin:$PATH" RIG_PROC=$t/proc
fail=0
check() { if [[ "$2" == "$3" ]]; then echo "ok   $1"; else echo "FAIL $1: got '$2' want '$3'"; fail=1; fi; }

"$here/rigbusy-guard.sh" gamepc 0 2>/dev/null; check "no game: deploy goes ahead" "$?" 0
mkdir -p "$t/proc/77"; echo AssettoCorsaEVO >"$t/proc/77/comm"; printf 'x\0' >"$t/proc/77/cmdline"
msg=$("$here/rigbusy-guard.sh" gamepc 0 2>&1); check "game: refused" "$?" 3
[[ "$msg" == *"evo is running"* ]]; check "says which game" "$?" 0
"$here/rigbusy-guard.sh" gamepc 1 2>/dev/null; check "dry run only notes it" "$?" 0
"$here/rigbusy-guard.sh" gamepc 0 --even-if-game 2>/dev/null; check "--even-if-game overrides" "$?" 0
msg=$("$here/rigbusy-guard.sh" "" 0 2>&1); check "no host: checks this PC" "$?" 3
[[ "$msg" == *"on this PC"* ]]; check "says this PC" "$?" 0
exit $fail
