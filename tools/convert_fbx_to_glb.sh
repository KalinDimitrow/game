#!/usr/bin/env bash
# Every directory under raw_assets/ that directly holds .fbx files is one
# character: one file with the model and no animation, plus animation files.
# Each .fbx becomes its own .glb at the same relative path under data/assets/.
# See tools/convert_fbx_dir.py for the checks.
#
# Usage: convert_fbx_to_glb.sh [--tolerance-mm N]   (default 1)
# Requires: blender on PATH (override with BLENDER_BIN).
set -euo pipefail

TOOLS_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
GAME_DIR="$(dirname "$TOOLS_DIR")"
RAW_DIR="$GAME_DIR/raw_assets"
ASSETS_DIR="$GAME_DIR/data/assets"
BLENDER_BIN="${BLENDER_BIN:-blender}"

TOLERANCE_MM=1
while [[ $# -gt 0 ]]; do
    case "$1" in
        --tolerance-mm) TOLERANCE_MM="$2"; shift 2 ;;
        *) echo "Unknown argument: $1" >&2; exit 2 ;;
    esac
done

find "$RAW_DIR" -type f -iname "*.zip" -print0 | while IFS= read -r -d '' zip; do
    dir="$(dirname "$zip")"
    echo "Extracting: ${zip#"$RAW_DIR"/}"
    python3 -m zipfile -e "$zip" "$dir"
done

find "$RAW_DIR" -type f -iname "*.fbx" -printf '%h\0' | sort -zu | while IFS= read -r -d '' dir; do
    rel="${dir#"$RAW_DIR"/}"
    echo "Converting: $rel"
    "$BLENDER_BIN" --background --python-exit-code 1 \
        --python "$TOOLS_DIR/convert_fbx_dir.py" -- \
        "$dir" "$ASSETS_DIR/$rel" --tolerance-mm "$TOLERANCE_MM"
done

echo "Done."
