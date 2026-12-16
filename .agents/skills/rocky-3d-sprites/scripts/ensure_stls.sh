#!/usr/bin/env bash
set -euo pipefail

CACHE_ROOT="${ROCKY_STL_CACHE:-$HOME/.cache/rocky-pet}"
STL_DIR="$CACHE_ROOT/rocky-statue-figure-files/Action_figure_Unsupported_STLS"
ZIP_URL="https://d95a3luo0amge.cloudfront.net/d6cc3a10-c539-4b91-9b9d-3cc2c4e7880d/projecthailmary/images/project_hail_mary_self_print_rocky.zip"

REQUIRED=(torso.stl 1-A.stl 1-B.stl 1-C.stl 2-A.stl 2-B.stl 3-A.stl 3-B.stl 4-A.stl 4-B.stl 5-A.stl 5-B.stl)

all_present() {
  for f in "${REQUIRED[@]}"; do
    [[ -f "$STL_DIR/$f" ]] || return 1
  done
  return 0
}

if all_present; then
  echo "OK: Rocky STLs ready at $STL_DIR"
  exit 0
fi

echo "Downloading official Rocky 3D STL pack (~151 MB) into $CACHE_ROOT ..."
mkdir -p "$CACHE_ROOT"
TMP_ZIP="$CACHE_ROOT/project_hail_mary_self_print_rocky.zip"
curl -fSL "$ZIP_URL" -o "$TMP_ZIP"
unzip -oq "$TMP_ZIP" \
  "rocky-statue-figure-files/Action_figure_Unsupported_STLS/*" \
  "rocky-statue-figure-files/statue_unsupported/*" \
  -d "$CACHE_ROOT"
rm -f "$TMP_ZIP"

if all_present; then
  echo "OK: Extracted Rocky STLs to $STL_DIR"
else
  echo "ERROR: Missing expected STL files in $STL_DIR" >&2
  exit 1
fi
