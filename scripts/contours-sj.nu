#!/usr/bin/env nu

# Contours for Svalbard from the 5 m smoothed DEM that shading-sj.nu left
# behind. ONE run in EPSG:3413, the CRS the ArcticDEM mosaic ships in.
#
# Output: <18TB>/sj/sj_contours.gpkg (EPSG:3413)
#
# Must come from the smoothed DEM: /mnt/osm/sj/smooth2m is the
# feature-preserving-smoothed window downsampled to 5 m. If it is empty, run
# shading-sj.nu first.
#
# INTERVAL 10 m, as everywhere except the Netherlands. Newtontoppen is 1713 m,
# so the range is ordinary.
#
# NODATA IS -9999, inherited from the ArcticDEM tiles and carried through
# smooth2m untouched — shading.nu deliberately does not relabel it, so this has
# to match what the tiles declare.
#
# THE SEA IS FLATTENED, NOT MASKED, AND THAT IS WHY below_to IS SET. ArcticDEM
# gives the open ocean a dithered near-zero SURFACE, not nodata: ±0.02 m in the
# raw mosaic, and smoothing widens it to about -3.5 m in places. A 0 m level
# cuts that dither continuously and would ring the entire ocean.
#
# CLAMPING IT TO EXACTLY 0.0 DRAWS NOTHING. A level is emitted where the
# surface CROSSES it, and equality is not a crossing — measured on a 12 km
# coastal window, a sea set to 0.0 yields the same output as masking it: the
# lowest level is 10 m. Set just below zero it yields the coastline (140
# features, 70.7 km in that window) and the flat ocean still yields nothing.
#
# WHY THIS MATTERS: masking the sea instead costs the 0 m coastline entirely,
# and 7.39% of Svalbard's land — about 4500 km², averaging a kilometre inland —
# sits below the 10 m level that would then be the lowest line drawn.
#
# max: 2000 catches blunders above the terrain. A single high pixel makes
# gdal_contour emit a tiny ring at EVERY level between it and the ground, so
# the pixel has to go, not its value.
#
# FIVE OFFSET PASSES, SEQUENTIAL. 15.6 Gpx over ~170 levels is close to the
# shape that OOM-killed Bayern in one pass, and each pass writes its own
# resumable partial, so an interruption costs one pass rather than the run.
#
# ── HANDOFF TO POSTGIS ────────────────────────────────────────────────────────
#
# One zone now, so ONE splitter-rs run:
#
#      DATABASE_URL="postgresql://martin@%2Fvar%2Frun%2Fpostgresql/martin" \
#        /home/martin/fm/splitter/target/release/splitter-rs \
#          --source-gpkg <18TB>/sj/sj_contours.gpkg \
#          --source-table cont_sj_dtm --dest-table contours_sj \
#          --source-epsg 3413 --split-max-points 1000 \
#          --simplify-tolerance 2 --commit-interval 1000 --drop-existing
#
# NOTE THE COLUMN RENAME: the GPKG carries `height`, splitter-rs lands it as
# `height_m`. A DELETE written against `height` fails with "column does not
# exist" and anything meant to be dropped stays.
#
# The URL above is the UNIX SOCKET form, which peer-authenticates and needs no
# password. splitter-rs reads neither $PGPASSWORD nor ~/.pgpass. Pass
# --simplify-tolerance explicitly; the default of 1.0 loads a much denser table.
#
# RESTORING ONTO fm5 — TWO TRAPS, BOTH MET IN PRODUCTION:
#
#   1. RUN pg_restore AS `freemap`, NOT AS postgres. `--no-owner` means "give it
#      to the restoring role", not "keep the owner". Restoring as postgres
#      produces a table owned by postgres with no ACL, the renderer connects as
#      `freemap`, and every contour query fails with permission denied — with no
#      error in the journal.
#
#   2. PASS THE TABLESPACE. fm5 keeps contours in `contours_ts`, and
#      --no-tablespaces (needed because the dump carries this box's osm_ext,
#      which does not exist there) silently drops the table onto pg_default.
#
#      sudo -u freemap env PGOPTIONS='-c default_tablespace=contours_ts' \
#        pg_restore --dbname=freemap --no-owner --no-privileges \
#        --no-tablespaces --single-transaction /tmp/contours_sj.dump
#
#   3. ONE TABLE PER HILLSHADING CODE, AND TWO SEPARATE ENV LISTS. The renderer
#      looks for contours_<code>, so this loads into contours_sj. Adding the
#      code to MAPRENDER_HILLSHADING_HIERARCHY turns on SHADING ONLY --
#      MAPRENDER_CONTOUR_COUNTRIES is a separate list and must get the code too,
#      before the `_` fallback that ends it. Miss it and X-Attribution shows
#      `ssj` with no `csj`, with nothing logged.
#
# Resumable: the VRT, consolidated raster and each offset partial are skipped
# if present.
#
# If the source tiles change under a re-run, delete the VRT and the
# consolidated raster too — both are skipped on existence.
#
# Run via:
#   nice ~/miniforge3/bin/conda run --no-capture-output -n geo nu ~/fm/freemap-outdoor-map/scripts/contours-sj.nu

use lib/gdal.nu
use lib/contours.nu

const EPSG = "EPSG:3413"

gdal require-proj $EPSG "contours-sj.nu"

let DRIVE = (gdal find-drive)
print $"==> drive: ($DRIVE)"

let data_dir = "/mnt/osm/sj"
let src_dir  = $"($data_dir)/smooth2m"
if (glob $"($src_dir)/*.tif" | is-empty) {
    error make {msg: $"($src_dir) is empty — run shading-sj.nu first"}
}

contours run {
    code:         "sj"
    data_dir:     $data_dir
    src_dir:      $src_dir
    vrt:          $"($data_dir)/sj_dem_5m.vrt"
    dem_tif:      $"($DRIVE)/sj/sj_dem_5m.tif"
    gpkg:         $"($DRIVE)/sj/sj_contours.gpkg"
    table:        "cont_sj_dtm"                # layer name inside the GPKG
    height_col:   "height"
    nodata:       "-9999"
    valid_range:  {min: 0.05, max: 2000, below_to: -0.01}   # flattens the sea — see header
    epsg:         $EPSG
    interval:     10
    off_interval: 50                           # five passes
    parallel_off: 1
    cachemax_mb:  8192
}
