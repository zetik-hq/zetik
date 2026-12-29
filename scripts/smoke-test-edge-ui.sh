#!/usr/bin/env bash
set -euo pipefail

# Starts a zetik-edge binary and checks that it serves its web interfaces.
#
# A daemon compiled without apps/<ui>/dist still answers 200, with a fallback
# page and an x-zetik-ui-fallback header. This is the check on the binary that
# ships. It needs only bash and coreutils, to run in a bare container.
#
# The daemon runs in an empty directory that is removed afterwards.
#
# Usage:
#   scripts/smoke-test-edge-ui.sh <binary> <port> [<serve option>...]

if [ "$#" -lt 2 ]; then
  echo "Usage: $0 <binary> <port> [<serve option>...]" >&2
  exit 2
fi
BINARY="$(realpath "$1")"
PORT="$2"
shift 2
START_TIMEOUT_SECONDS=30

WORK_DIR="$(mktemp -d)"
DAEMON_PID=""
cleanup() {
  if [ -n "$DAEMON_PID" ]; then
    kill "$DAEMON_PID" 2>/dev/null || true
    wait "$DAEMON_PID" 2>/dev/null || true
  fi
  rm -rf -- "$WORK_DIR"
}
trap cleanup EXIT

fail() {
  echo "ERROR: $*" >&2
  echo "--- output of ${BINARY}" >&2
  tail -n 20 "${WORK_DIR}/daemon.log" >&2
  exit 1
}

# Prints the status line and the headers of a GET, without the carriage returns.
response_head() {
  local line
  exec 3<>"/dev/tcp/127.0.0.1/${PORT}" || return 1
  printf 'GET %s HTTP/1.1\r\nHost: 127.0.0.1:%s\r\nConnection: close\r\n\r\n' "$1" "$PORT" >&3
  while IFS= read -r -t 10 line <&3; do
    line="${line%$'\r'}"
    [ -n "$line" ] || break
    printf '%s\n' "$line"
  done
  exec 3>&-
}

cd "$WORK_DIR"
"$BINARY" serve --bind "127.0.0.1:${PORT}" --db "${WORK_DIR}/edge.db" "$@" \
  >"${WORK_DIR}/daemon.log" 2>&1 &
DAEMON_PID=$!

deadline=$((SECONDS + START_TIMEOUT_SECONDS))
until (exec 3<>"/dev/tcp/127.0.0.1/${PORT}") 2>/dev/null; do
  kill -0 "$DAEMON_PID" 2>/dev/null || fail "${BINARY} stopped before it answered"
  [ "$SECONDS" -lt "$deadline" ] || fail "${BINARY} does not answer after ${START_TIMEOUT_SECONDS} s"
  sleep 0.2
done

for path in / /station/; do
  head="$(response_head "$path")" || fail "${BINARY} does not answer on ${path}"
  status="$(printf '%s\n' "$head" | head -n 1 | cut -d ' ' -f 2)"
  [ "$status" = "200" ] || fail "${BINARY} answers ${status:-nothing} on ${path}"
  if [[ "${head,,}" == *$'\n'x-zetik-ui-fallback:* ]]; then
    fail "${BINARY} serves the fallback page on ${path}"
  fi
done
echo "${BINARY} serves its web interfaces"
