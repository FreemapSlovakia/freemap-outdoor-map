#!/usr/bin/env bash
# Download the ArcticDEM v4.1 2 m mosaic over Svalbard and put it on the same
# vertical datum as every other source here. Alternative to download-sj.nu.
#
# 65 tiles, 28.7 GB on the wire, discovered through PGC's STAC rather than
# hard-coded:
#   https://stac.pgc.umn.edu/api/v1/search   collection arcticdem-mosaics-v4.1-2m
#
# WHY. NPI's S0 is clean data with one visible flaw: stereo correlation leaves
# chevron fans over low-texture snow and shadowed slopes, worst on the ice
# caps, and they survive smoothing into the hillshade. ArcticDEM over the same
# ground has none. Measured at six sites its per-pixel roughness is 2-10x LOWER
# than NPI's -- not less terrain, less noise, since that statistic cannot tell
# a chevron from a crag.
#
# HEIGHTS ARE ELLIPSOIDAL AND ARE SHIFTED ON ARRIVAL. ArcticDEM ships WGS84
# ellipsoidal heights; everything else here is orthometric. Measured against
# NPI over 600 points the offset is +34.42 m, sd 1.60, and EGM2008 gives
# -34.006 m at the same spot, so EGM2008 is the model. IT IS NOT A CONSTANT:
# -34.0 m at Isfjorden, -26.4 m at Austfonna, -33.5 m at Bjornoya. Subtracting
# a number would warp the archipelago; only the grid is correct.
#
# NEEDS THE EGM2008 GRID, or the warp quietly falls back to a ballpark
# transform and shifts nothing:
#     projsync --file us_nga_egm08_25.tif
#
# THE SHIFT BLOATS THE FILES about 14x on smooth ground: it replaces clean
# stored values with interpolated ones, so the low float bits stop compressing.
# A 43 MB sea tile becomes 597 MB. Budget ~40-80 GB for the corrected set.
#
# -of GTiff IS NOT OPTIONAL. The output is written to a .tmp name and renamed,
# and gdalwarp infers its driver from the extension: given one it does not
# know it exits 1 having printed NOTHING AT ALL, not one byte on stderr. That
# silence cost hours -- it looks exactly like a broken environment.
#
# LICENCE, READ AT ITS MOST RESTRICTIVE. PGC's guide says CC BY 4.0 in one
# place and "no license" in another, the AWS registry says CC BY 4.0, Harvard
# Dataverse says CC4 with additional terms. We take the strictest that still
# permits use: CC BY 4.0 plus PGC's acknowledgement policy, whose "Graphics and
# Illustrations Derived from PGC DEMs (hillshades, panoramas)" clause is
# exactly our product. All three required lines go in source.json.
#
# Resumable: a tile whose *_egm2008.tif exists is skipped.
#
#   bash scripts/download-sj-arcticdem.sh [PARALLEL]

set -uo pipefail

ROOT=/run/media/martin/18TB/sj_ad
DEM=$ROOT/dem
RAW=$ROOT/raw
BBOX='[9.0,73.9,34.5,81.2]'
PARALLEL=${1:-4}
FLOOR_GB=60

mkdir -p "$DEM" "$RAW"

grid=$(ls "${PROJ_DATA:-/usr/share/proj}"/us_nga_egm08_25.tif 2>/dev/null) || {
  echo "EGM2008 grid missing — run: projsync --file us_nga_egm08_25.tif" >&2; exit 1; }
echo "==> geoid grid: $grid"

if [ ! -s "$ROOT/urls.txt" ]; then
  echo "==> querying STAC"
  curl -sS --max-time 120 -A curl -X POST https://stac.pgc.umn.edu/api/v1/search \
    -H 'Content-Type: application/json' \
    --data-raw "{\"collections\":[\"arcticdem-mosaics-v4.1-2m\"],\"bbox\":$BBOX,\"limit\":400}" \
  | python3 -c "
import json,sys
d=json.load(sys.stdin)
u=sorted({f['assets']['dem']['href'] for f in d.get('features',[]) if 'dem' in f.get('assets',{})})
assert len(u) >= 40, f'only {len(u)} tiles returned'
print('\n'.join(u))" > "$ROOT/urls.txt"
fi
total=$(wc -l < "$ROOT/urls.txt")
echo "==> $total tiles, $PARALLEL at a time"

one() {
  url=$1
  name=${url##*/}
  stem=${name%_dem.tif}
  out=$DEM/${stem}_egm2008.tif
  raw=$RAW/$name
  [ -s "$out" ] && { echo "  skip  $stem"; return 0; }
  avail=$(df -B1G --output=avail "$ROOT" | tail -1 | tr -d ' ')
  [ "$avail" -lt "$FLOOR_GB" ] && { echo "  STOP  only ${avail}G left"; return 2; }

  [ -s "$raw" ] || curl -sS -L --fail --retry 4 --retry-delay 5 --retry-all-errors \
      --max-time 3600 -A curl -o "$raw" "$url" || { rm -f "$raw"; echo "  FAIL(dl) $stem"; return 1; }

  read -r w n e s < <(gdalinfo -json "$raw" | python3 -c "
import json,sys; c=json.load(sys.stdin)['cornerCoordinates']
print(c['upperLeft'][0], c['upperLeft'][1], c['lowerRight'][0], c['lowerRight'][1])")

  # Vertical shift only; grid pinned to the source so no horizontal resampling.
  # PREDICTOR=3 is the float predictor; 2 is for integers and compresses worse.
  if gdalwarp -q -overwrite -of GTiff \
       -s_srs 'EPSG:3413+4979' -t_srs 'EPSG:3413+3855' \
       -te "$w" "$s" "$e" "$n" -tr 2 2 -r near \
       -co COMPRESS=ZSTD -co ZSTD_LEVEL=9 -co PREDICTOR=3 -co TILED=YES \
       -co BIGTIFF=YES -co NUM_THREADS=4 -co SPARSE_OK=TRUE \
       -wo NUM_THREADS=4 --config GDAL_CACHEMAX 1024 \
       "$raw" "$out.tmp"; then
    mv "$out.tmp" "$out"; rm -f "$raw"
    echo "  ok    $stem   $(df -BG --output=avail "$ROOT" | tail -1 | tr -d ' ') free"
  else
    rm -f "$out.tmp"; echo "  FAIL(warp) $stem"; return 1
  fi
}
# A plain job loop, not `export -f` + xargs: the exported-function form failed
# every tile instantly with no output anywhere, and this is not worth debugging.
while read -r url; do
  while [ "$(jobs -rp | wc -l)" -ge "$PARALLEL" ]; do wait -n; done
  one "$url" 2>>"$ROOT/errors.log" &
done < "$ROOT/urls.txt"
wait

echo
echo "==> $(ls "$DEM"/*.tif 2>/dev/null | wc -l)/$total tiles on EGM2008, $(du -sh "$DEM" 2>/dev/null | cut -f1)"
