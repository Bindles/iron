#!/usr/bin/env sh
# The committed archive must match the current up/ sources.
# The comparison ignores CRLF because a Windows checkout may add it.
set -eu

archive=site/public/iron-core/up.tgz
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

compare() {
  name=$1
  tar -xOzf "$archive" "package/$name" | tr -d '\r' > "$tmp/archive"
  tr -d '\r' < "up/$name" > "$tmp/source"
  if ! cmp -s "$tmp/archive" "$tmp/source"; then
    echo "$archive is stale for up/$name" >&2
    diff -u "$tmp/source" "$tmp/archive" >&2 || true
    exit 1
  fi
}

compare up.mjs
compare package.json
compare README.md
echo "UP archive matches up/ sources"
