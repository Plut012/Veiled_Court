#!/bin/bash
# ──────────────────────────────────────────────────────────────
#  Veiled Court — open the court
#
#    ./run.sh             build, start, show the link, follow the court's log
#                         (ctrl+c closes the court)
#    ./run.sh -d          the same, but leave the court running in the background
#    ./run.sh stop        close a court left running
#
#    MOCK=1 ./run.sh      random-move engine: instant, no nets to download
#    PORT=8080 ./run.sh   serve on another port
#
#  Needs podman or docker.
# ──────────────────────────────────────────────────────────────

set -euo pipefail
cd "$(dirname "$0")"

IMAGE="veiled-court"
NAME="veiled-court"
PORT="${PORT:-3000}"
URL="http://localhost:$PORT"

# Colour only when a person is watching
if [ -t 1 ]; then
    GOLD=$'\033[38;5;179m'; DIM=$'\033[2m'; RED=$'\033[31m'; BOLD=$'\033[1m'; OFF=$'\033[0m'
else
    GOLD=""; DIM=""; RED=""; BOLD=""; OFF=""
fi

say()  { printf '  %s·%s %s\n' "$DIM" "$OFF" "$*"; }
fail() { printf '\n  %s✗ %s%s\n\n' "$RED" "$*" "$OFF" >&2; exit 1; }

printf '\n  %s❖  V E I L E D   C O U R T%s\n\n' "$GOLD" "$OFF"

# ── container engine ──
if command -v podman >/dev/null 2>&1; then
    ENGINE=podman
elif command -v docker >/dev/null 2>&1; then
    ENGINE=docker
else
    fail "the court needs podman or docker — install one, then run this again"
fi

DETACH=0
case "${1:-}" in
    "") ;;
    -d|--detach) DETACH=1 ;;
    stop)
        $ENGINE rm -f "$NAME" >/dev/null 2>&1 || true
        say "the court rests"
        echo
        exit 0
        ;;
    *) fail "unknown option '$1' — try ./run.sh, ./run.sh -d or ./run.sh stop" ;;
esac

# ── nets ──
if [ "${MOCK:-0}" = "1" ]; then
    say "mock engine — the spirits move at random, no nets needed"
elif [ -s nets/kata1-b18c384nbt.bin.gz ] && [ -s nets/b18c384nbt-humanv0.bin.gz ]; then
    say "the nets are here"
else
    say "gathering the nets (two files, about 200MB, first run only)"
    ./scripts/download_nets.sh || fail "the nets could not be gathered"
fi

# ── build ──
BUILD_LOG="$(mktemp -t veiled-court-build.XXXXXX)"
if [ -z "$($ENGINE images -q "$IMAGE" 2>/dev/null)" ]; then
    say "building the court (a few minutes the first time)…"
else
    say "building what changed…"
fi
started=$SECONDS
if ! $ENGINE build -f Dockerfile -t "$IMAGE" . >"$BUILD_LOG" 2>&1; then
    tail -n 30 "$BUILD_LOG" >&2
    fail "the build failed — its last lines are above, the whole log is in $BUILD_LOG"
fi
rm -f "$BUILD_LOG"
say "built in $((SECONDS - started))s"

# ── start ──
$ENGINE rm -f "$NAME" >/dev/null 2>&1 || true

RUN_ARGS=(-d --name "$NAME" -p "$PORT:3000")
if [ "${MOCK:-0}" = "1" ]; then
    RUN_ARGS+=(-e KATAGO_BINARY=/app/scripts/mock_katago.sh -e KATAGO_MODEL=/app/kitsune)
else
    RUN_ARGS+=(-v "$(pwd)/nets:/app/models:ro,Z")
fi

$ENGINE run "${RUN_ARGS[@]}" "$IMAGE" >/dev/null \
    || fail "the court could not start — is port $PORT already in use?"

is_running() { [ "$($ENGINE inspect -f '{{.State.Running}}' "$NAME" 2>/dev/null)" = "true" ]; }

awake=0
for _ in $(seq 1 60); do
    if curl -fs "$URL/health" >/dev/null 2>&1; then awake=1; break; fi
    is_running || break
    sleep 0.5
done
if [ "$awake" != "1" ]; then
    $ENGINE logs "$NAME" 2>&1 | tail -n 20 >&2 || true
    $ENGINE rm -f "$NAME" >/dev/null 2>&1 || true
    fail "the court did not wake — what it said is above"
fi

# ── the link ──
lan_ip() {
    { hostname -I 2>/dev/null | awk '{print $1}'; } || true
    if command -v ipconfig >/dev/null 2>&1; then ipconfig getifaddr en0 2>/dev/null || true; fi
}
printf '\n  %s✦ the court is open%s   →   %s%s%s\n' "$GOLD" "$OFF" "$BOLD" "$URL" "$OFF"
ip="$(lan_ip | head -n 1)"
if [ -n "$ip" ]; then
    printf '  %s  on your network%s     →   http://%s:%s\n' "$DIM" "$OFF" "$ip" "$PORT"
fi

if [ "$DETACH" = "1" ]; then
    printf '\n'
    say "left running in the background"
    printf '      %swatch%s   %s logs -f %s\n' "$DIM" "$OFF" "$ENGINE" "$NAME"
    printf '      %sclose%s   ./run.sh stop\n\n' "$DIM" "$OFF"
    exit 0
fi

# ── follow the court until ctrl+c ──
printf '\n  %sctrl+c closes the court%s\n\n' "$DIM" "$OFF"

close() {
    trap - INT TERM
    $ENGINE rm -f "$NAME" >/dev/null 2>&1 || true
    printf '\n'
    say "the court rests"
    echo
    exit 0
}
trap close INT TERM

# The server's own "listening" line names the port inside the container; the link above is the real one
$ENGINE logs -f "$NAME" 2>&1 | grep --line-buffered -v "the court is listening" || true

# The log ended without ctrl+c: the court stopped by itself
trap - INT TERM
$ENGINE rm -f "$NAME" >/dev/null 2>&1 || true
fail "the court closed on its own — what it said is above"
