#!/usr/bin/env bash
# Assemble the project website into one folder (#287): the files in site/ plus
# the screenshots it uses from docs/images/guide and the app icons from
# web/public, so no image is kept twice in the repo. Fails if the result is
# over 3 MB or a page names an image that is not there.
#
#   site/build.sh [OUT]     default OUT: site/_site
#
# Preview: site/build.sh && python3 -m http.server -d site/_site 8000
set -euo pipefail

here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
root=$(cd "$here/.." && pwd)
out=${1:-"$here/_site"}

rm -rf "$out"
mkdir -p "$out/img"
cp "$here"/*.html "$here"/*.css "$here"/*.js "$here"/*.svg "$here"/og.jpg "$out/"
cp "$root/web/public/icon-192.png" "$root/web/public/apple-touch-icon.png" "$out/img/"

# Every img/<name>.webp the pages use, copied from docs/images/guide.
for name in $(grep -ohE 'img/[a-z0-9_-]+\.webp' "$here"/*.html | sort -u | sed 's|^img/||'); do
  src="$root/docs/images/guide/$name"
  [[ -f $src ]] || { echo "site/build.sh: missing image $src" >&2; exit 1; }
  cp "$src" "$out/img/"
done

# Every local src/href resolves.
missing=$(grep -ohE '(src|href)="[^"#:]+"' "$here"/*.html | sed -E 's/^(src|href)="//; s/"$//' | sort -u \
  | while read -r p; do [[ -e $out/$p ]] || echo "$p"; done)
[[ -z $missing ]] || { echo "site/build.sh: broken local links: $missing" >&2; exit 1; }

kb=$(du -sk "$out" | cut -f1)
(( kb <= 3072 )) || { echo "site/build.sh: site is ${kb} KB, over the 3 MB budget" >&2; exit 1; }
echo "site/build.sh: $out (${kb} KB)"
