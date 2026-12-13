#!/usr/bin/env sh
# The committed archive must match the current up/ sources.
# The comparison ignores CRLF because a Windows checkout may add it.
set -eu

archive=site/public/iron-core/up.tgz
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

{
  for file in up/*.mjs up/examples/* up/package.json up/README.md up/LICENSE; do
    printf '%s\n' "${file#up/}"
  done
} | sort > "$tmp/expected"

tar -tzf "$archive" | sed -n 's#^package/\(.\+\)$#\1#p' | sort > "$tmp/actual"

if ! diff -u "$tmp/expected" "$tmp/actual"; then
  echo "$archive does not contain the current up/ file list" >&2
  exit 1
fi

while IFS= read -r name; do
  tar -xOzf "$archive" "package/$name" | tr -d '\r' > "$tmp/archive"
  tr -d '\r' < "up/$name" > "$tmp/source"
  if ! cmp -s "$tmp/archive" "$tmp/source"; then
    echo "$archive is stale for up/$name" >&2
    diff -u "$tmp/source" "$tmp/archive" >&2 || true
    exit 1
  fi
done < "$tmp/expected"

echo "UP archive matches up/ sources"
