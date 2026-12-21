#!/usr/bin/env sh
# Core Studio smoke test: sync check, crate tests, and a live HTTP run.
#
# Run from anywhere:  sh examples/core-studio/smoke.sh
set -eu

here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)
cd "$root"

echo "== iron core sync --check"
if [ -x target/debug/iron.exe ]; then
    iron="$root/target/debug/iron.exe"
else
    iron="$root/target/debug/iron"
fi
if [ ! -x "$iron" ]; then
    cargo build -p iron-cli
fi
(cd "$root/examples/core-studio" && "$iron" core sync --check)

echo "== iron core sync --from each view"
for view in blog.rb blog.py blog.rs; do
    (cd "$root/examples/core-studio" && "$iron" core sync --from "core/views/$view")
done
(cd "$root/examples/core-studio" && "$iron" core sync --check)

echo "== cargo test -p core-studio"
cargo test -p core-studio

echo "== live HTTP"
cargo build -p core-studio
port=${CORE_STUDIO_PORT:-3917}
base="http://127.0.0.1:$port"
tmp=${TMPDIR:-/tmp}
log="$tmp/core-studio-smoke-$$.log"
body="$tmp/core-studio-smoke-$$.json"
if [ -x target/debug/core-studio.exe ]; then
    binary=target/debug/core-studio.exe
else
    binary=target/debug/core-studio
fi
HOST=127.0.0.1 PORT="$port" "$binary" >"$log" 2>&1 &
pid=$!
trap 'kill "$pid" 2>/dev/null || true; rm -f "$log" "$body"' EXIT

tries=0
until curl -fsS "$base/posts" >/dev/null 2>&1; do
    tries=$((tries + 1))
    if [ "$tries" -gt 100 ]; then
        echo "FAIL core-studio did not start on $base"
        cat "$log"
        exit 1
    fi
    sleep 0.1
done

check() {
    if [ "$2" != "$3" ]; then
        echo "FAIL $1: expected $2, got $3"
        exit 1
    fi
    echo "ok $1: $2"
}

post() {
    curl -s -o "$body" -w '%{http_code}' -X POST "$base/posts" \
        -H 'Content-Type: application/json' -d "$1"
}

status=$(post '{"title":"Hello","published":true}')
check "create" 201 "$status"
grep -q '"title":"Hello"' "$body" || {
    echo "FAIL create body"
    cat "$body"
    exit 1
}
grep -q '"id":1' "$body" || {
    echo "FAIL create id"
    cat "$body"
    exit 1
}

status=$(curl -s -o /dev/null -w '%{http_code}' "$base/posts/1")
check "show" 200 "$status"
status=$(curl -s -o /dev/null -w '%{http_code}' -X DELETE "$base/posts/1")
check "destroy guard" 409 "$status"
status=$(curl -s -o /dev/null -w '%{http_code}' -X PATCH "$base/posts/1" \
    -H 'Content-Type: application/json' -d '{"title":"Hello again","published":false}')
check "update" 200 "$status"
status=$(curl -s -o /dev/null -w '%{http_code}' -X DELETE "$base/posts/1")
check "destroy" 204 "$status"
status=$(curl -s -o /dev/null -w '%{http_code}' "$base/posts/1")
check "missing" 404 "$status"
status=$(post '{"title":"   ","published":false}')
check "validate" 422 "$status"
status=$(post '{"title":"Hi"}')
check "missing field" 400 "$status"
grep -q 'invalid body: missing field `published`' "$body" || {
    echo "FAIL missing field body"
    cat "$body"
    exit 1
}
status=$(curl -s -o /dev/null -w '%{http_code}' "$base/posts/abc")
check "bad id" 400 "$status"

echo "core-studio smoke passed"
