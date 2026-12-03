#!/usr/bin/env bash
# Raises Arbor's version everywhere it is written, and prints the new one.
#
#   scripts/next-version.sh patch    0.2.1 -> 0.2.2
#   scripts/next-version.sh minor    0.2.1 -> 0.3.0
#   scripts/next-version.sh major    0.2.1 -> 1.0.0
#
# The version is written in the workspace's Cargo.toml, in the crates that name each other,
# in Cargo.lock, and in the desktop app's package files and Tauri settings. The release
# workflow runs this; it changes files and nothing else, so it is safe to try by hand and
# undo with `git checkout .`.
set -euo pipefail

step=${1:-patch}
cd "$(dirname "$0")/.."

old=$(sed -n 's/^version = "\([0-9]*\.[0-9]*\.[0-9]*\)"$/\1/p' Cargo.toml | head -n 1)
if [ -z "$old" ]; then
  echo "Could not read the version from Cargo.toml." >&2
  exit 1
fi

IFS=. read -r major minor patch <<<"$old"
case "$step" in
  patch) patch=$((patch + 1)) ;;
  minor) minor=$((minor + 1)); patch=0 ;;
  major) major=$((major + 1)); minor=0; patch=0 ;;
  *) echo "Say patch, minor or major, not \"$step\"." >&2; exit 1 ;;
esac
new="$major.$minor.$patch"
was=${old//./\\.}

# The workspace's own version, and the crates that ask for one another by it.
sed -i "s/^version = \"$was\"$/version = \"$new\"/" Cargo.toml
sed -i "s/^\(arbor-[a-z]* = { version = \"\)$was\"/\1$new\"/" \
  crates/*/Cargo.toml desktop/src-tauri/Cargo.toml

# Cargo.lock: only Arbor's own packages, which are the ones with no source line. Other
# packages may happen to share the number.
awk -v was="$old" -v now="$new" '
  /^name = "arbor-/ { ours = 1; print; next }
  ours && $0 == "version = \"" was "\"" { print "version = \"" now "\""; ours = 0; next }
  { ours = 0; print }
' Cargo.lock > Cargo.lock.next
mv Cargo.lock.next Cargo.lock

# The desktop app: Tauri's settings, and the package files.
sed -i "s/^\(  \"version\": \"\)$was\"/\1$new\"/" desktop/src-tauri/tauri.conf.json
sed -i "s/^\(  \"version\": \"\)$was\"/\1$new\"/" desktop/package.json
awk -v was="$old" -v now="$new" '
  !done_top && $0 == "  \"version\": \"" was "\"," { print "  \"version\": \"" now "\","; done_top = 1; next }
  !done_root && $0 == "      \"version\": \"" was "\"," { print "      \"version\": \"" now "\","; done_root = 1; next }
  { print }
' desktop/package-lock.json > desktop/package-lock.json.next
mv desktop/package-lock.json.next desktop/package-lock.json

# Every place must now say the new version, or the release would be built half-named.
for place in Cargo.toml desktop/src-tauri/tauri.conf.json desktop/package.json desktop/package-lock.json Cargo.lock; do
  if ! grep -q "\"$new\"" "$place"; then
    echo "$place was not changed to $new." >&2
    exit 1
  fi
done

echo "$new"
