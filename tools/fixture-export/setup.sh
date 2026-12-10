#!/usr/bin/env bash
# Prepares the git-updater checkout the exporter reads: a clone of the public repository,
# checked out at the pinned commit, with runtime dependencies installed (adm-zip is needed
# to load runner.js, install.js and selfupdate.js). The checkout lives OUTSIDE the Molt repo.
#
#   tools/fixture-export/setup.sh [target-dir]
#
# Default target: ${XDG_CACHE_HOME:-$HOME/.cache}/molt-fixture-export/git-updater
# Prints the checkout path on the last line.
set -euo pipefail

REPO_URL="https://github.com/PlayingKarrde/git-updater"
PINNED_SHA="e91c02d232be844b01e99edc4f7f6cd07c21c01e"

target="${1:-${XDG_CACHE_HOME:-$HOME/.cache}/molt-fixture-export/git-updater}"
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
molt_root="$(cd "$here/../.." && pwd)"
case "$(cd "$(dirname "$target")" 2>/dev/null && pwd || echo /)/$(basename "$target")" in
  "$molt_root"/*) echo "refusing to put the checkout inside the Molt repo: $target" >&2; exit 2 ;;
esac

if [ ! -d "$target/.git" ]; then
  mkdir -p "$(dirname "$target")"
  git clone --quiet "$REPO_URL" "$target"
fi
git -C "$target" fetch --quiet origin "$PINNED_SHA" 2>/dev/null || git -C "$target" fetch --quiet origin
git -C "$target" checkout --quiet --detach "$PINNED_SHA"

head="$(git -C "$target" rev-parse HEAD)"
if [ "$head" != "$PINNED_SHA" ]; then
  echo "checkout is at $head, expected $PINNED_SHA" >&2
  exit 1
fi
if [ -n "$(git -C "$target" status --porcelain --untracked-files=no)" ]; then
  echo "the checkout has local modifications; remove it and run setup again: $target" >&2
  exit 1
fi

(cd "$target" && npm ci --omit=dev --ignore-scripts --no-audit --no-fund --loglevel=error)
echo "$target"
