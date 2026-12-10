#!/usr/bin/env bash
# Re-fetches the release asset lists in releases/ from GitHub, using the `gh` CLI.
# The export itself NEVER does this: it reads the committed files, so it is offline and
# reproducible. Run this only to refresh or extend the corpus, then review the diff;
# fixtures must be regenerated afterwards (and will change, because releases move on).
#
#   ./fetch-releases.sh            # every repo in repos.txt
#   ./fetch-releases.sh owner/repo # one repo, using its repos.txt options
set -euo pipefail
cd "$(dirname "$0")"
mkdir -p releases
want="${1:-}"
while read -r line; do
  line="${line%%#*}"
  [[ -z "${line// }" ]] && continue
  read -r slug opts <<<"$line"
  [[ -n "$want" && "$slug" != "$want" ]] && continue
  prefix=""; mode=""
  for o in $opts; do
    case "$o" in tagPrefix=*) prefix="${o#tagPrefix=}";; mode=*) mode="${o#mode=}";; esac
  done
  out="releases/${slug/\//__}.json"
  shape='{tag: .tag_name, prerelease: .prerelease, assets: [.assets[].name]}'
  if [[ -n "$prefix" ]]; then
    # Same rule as src/github.js findByTagPrefix: first non-draft, non-prerelease release
    # whose tag starts with the prefix.
    gh api "repos/$slug/releases?per_page=100" \
      --jq "[.[] | select(.draft == false and .prerelease == false and (.tag_name | startswith(\"$prefix\")))][0] | $shape" > "$out.tmp"
  else
    gh api "repos/$slug/releases/latest" --jq "$shape" > "$out.tmp"
  fi
  # Wrap with the request that produced it, stable key order, assets sorted so a refetch diffs cleanly.
  node -e '
    const [slug, prefix, tmp, out] = process.argv.slice(1);
    const r = JSON.parse(require("fs").readFileSync(tmp, "utf8"));
    const [owner, repo] = slug.split("/");
    const o = { owner, repo, ...(prefix ? { tagPrefix: prefix } : {}), tag: r.tag, prerelease: r.prerelease, assets: r.assets.slice().sort() };
    require("fs").writeFileSync(out, JSON.stringify(o, null, 2) + "\n");
  ' "$slug" "$prefix" "$out.tmp" "$out"
  rm -f "$out.tmp"
  echo "fetched $slug"
done < repos.txt
