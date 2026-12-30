#!/bin/bash
# Download KataGo neural networks into nets/ (skips files already present).
# Used by run-local.sh.
#
#   standard net  kata1-b18c384nbt — strong and small enough to search on a CPU
#   human net     b18c384nbt-humanv0 — plays like people of a given rank or era
#
# Override the standard net with STANDARD_NET_URL=... (any KataGo .bin.gz net works;
# larger nets are stronger per visit and slower per move).

set -euo pipefail
cd "$(dirname "$0")/.."

STANDARD_NET="nets/kata1-b18c384nbt.bin.gz"
STANDARD_NET_URL="${STANDARD_NET_URL:-https://media.katagotraining.org/uploaded/networks/models/kata1/kata1-b18c384nbt-s9996604416-d4316597426.bin.gz}"
HUMAN_NET="nets/b18c384nbt-humanv0.bin.gz"
HUMAN_NET_URL="https://github.com/lightvector/KataGo/releases/download/v1.15.0/b18c384nbt-humanv0.bin.gz"

is_gzip() { [ -s "$1" ] && [ "$(head -c2 "$1" | od -An -tx1 | tr -d ' ')" = "1f8b" ]; }

fetch() { # fetch <file> <url> <label>
    is_gzip "$1" && return 0
    echo "── downloading $3 (~100MB, one time)..."
    curl -fL -o "$1" "$2" || true
    is_gzip "$1" || { rm -f "$1"; echo "error: could not download $3 from $2 — download it manually to $1" >&2; exit 1; }
}

mkdir -p nets
fetch "$STANDARD_NET" "$STANDARD_NET_URL" "standard net"
fetch "$HUMAN_NET" "$HUMAN_NET_URL" "human net"
