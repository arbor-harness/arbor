#!/usr/bin/env bash
# Prints the notes for a release: what changed since the release before it, one line for each
# commit, newest first. The commits say what each change lets someone do, so their first lines
# are the notes.
#
#   scripts/release-notes.sh v0.2.6
#
# It needs the whole history and the tags, and changes nothing. The release workflow runs it.
set -euo pipefail

tag=${1:?Say which tag, such as v0.2.6}
cd "$(dirname "$0")/.."
repo=${GH_REPO:-arbor-harness/arbor}

if ! git rev-parse -q --verify "refs/tags/$tag" >/dev/null; then
  echo "There is no tag $tag here." >&2
  exit 1
fi

# The release before this one, if there was one.
before=$(git describe --tags --abbrev=0 --match 'v[0-9]*' "$tag^" 2>/dev/null || true)
range=${before:+$before..}$tag

echo "Installers are below. See the README's \"Install it\" for which file is for you."
echo
if [ -n "$before" ]; then
  echo "## What changed since $before"
else
  echo "## What is in it"
fi
echo
# The commit that only raises the version says nothing a reader wants.
git log --no-merges --format='- %s' "$range" | grep -v -E '^- Call this version [0-9.]+$' || true
if [ -n "$before" ]; then
  echo
  echo "Every change: https://github.com/$repo/compare/$before...$tag"
fi
