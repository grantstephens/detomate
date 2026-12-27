#!/usr/bin/env bash
# Summarise the address lists fetch.sh downloaded into lists.sha256, one line per list: file, number of
# ranges, hash of the sorted ranges. Only the ranges count, so a reordered list or a new comment is not
# a change. .github/workflows/lists.yml cuts a release when the file changes.
#
# Fails, leaving lists.sha256 alone, when a list is gone or has lost more than half its ranges: an
# upstream that broke must not ship as an update. To drop a list on purpose, delete its line.
set -euo pipefail
cd "$(dirname "$0")"

new=$(mktemp)
trap 'rm -f "$new"' EXIT
for f in hosting/*.txt hosting/*.csv vpn/*.txt vpn/*.csv; do
  [ -s "$f" ] || continue
  # fetch.sh --with-x4bnet is for private testing: never part of an image.
  [[ $f == */x4bnet-* ]] && continue
  # The service reads the first column of a CSV and skips `#` comments; so does this.
  ranges=$(sed 's/\r$//; s/#.*//' "$f" | cut -d, -f1 | grep . | LC_ALL=C sort -u)
  printf '%s %s %s\n' "$f" "$(wc -l <<<"$ranges")" "$(sha256sum <<<"$ranges" | cut -d' ' -f1)"
done >"$new"

if [ -f lists.sha256 ]; then
  while read -r name count _; do
    now=$(awk -v n="$name" '$1 == n { print $2 }' "$new")
    if [ -z "$now" ] || [ $((now * 2)) -lt "$count" ]; then
      echo "error: $name went from $count ranges to ${now:-none}" >&2
      exit 1
    fi
  done <lists.sha256
fi
cp "$new" lists.sha256
