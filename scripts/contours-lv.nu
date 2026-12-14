#!/usr/bin/env nu

# Generate contour lines for Latvia from the smoothed DEM tiles that
# shading-lv.nu emitted along the way.
# Port of contours-ee.nu, which shares the interval and the flat ground.
# Output: <18TB>/lv/latvia_contours.gpkg, EPSG:3857.

# Must come from the smoothed DEM: contouring raw lidar gives spaghetti, every
# furrow and forest-floor speckle a closed loop. If /mnt/osm/lv/smooth2m is
# empty, run shading-lv.nu first.

# The consolidation pass is not skipped — gdal_contour over a many-thousand-tile
# VRT is pathologically slow, reopening tiles per scanline.

# EPSG:3857, BECAUSE THE SOURCE WAS RENDERED ON THE XYZ GRID. Latvia has no
# national-CRS DTM here, so these are projected metres: at 56.9 N one is 0.55 m
# of ground. It matters twice below — in the simplify tolerance, and in reading
# nothing else in this file as a true metre.

# INTERVAL 5 m, as in Estonia, Denmark, Flanders and the Netherlands. Latvia
# tops out at 311.6 m and is flat enough that 10 m would leave the uplands with
# almost nothing to draw; Estonia, the one source flatter still, settled on 5.

# THE RENDERER DRAWS THE 5 m LINES WHERE THEY MATTER. Its height filter is
# `% 50` at z12, `% 20` at z13-14 and `% 5` from z15 up, so the extra lines
# appear at the zooms where flat country is examined closely and nowhere below.

# NODATA IS THE Int32 SENTINEL, NOT -9999. shading-lv.nu runs with `unscale`, so
# -unscale left the sentinel in place and the smoothed tiles declare
# -2147483648. A band relabelled -9999 would hand gdal_contour a 214-million
# level range it refuses outright.

# TODO: 118 of the 4,485,007 contours sit below 0 m, in two clusters — a few
# nested rings each, 6 to 136 m long, at 21.57403,57.09304 on the Kurzeme coast
# and 24.3673,56.9760 southeast of Riga. The nesting is the signature of a single
# deep spike in the surface; whether it is a real pit floor or a lidar artifact is
# unchecked. Left in: 0.0026% of features, below the size anything renders at.
#
# THERE IS NO SEA IN THE SOURCE. Class 2 ground over land only: 713,920 sampled
# valid pixels hold no exact zero, so unlike Estonia and Denmark there is no
# shoreline clamp at 0.00 to mask. The water bodies the fill passes closed are
# inland and carry real heights.

# ── HANDOFF TO POSTGIS ────────────────────────────────────────────────────────
#
#      DATABASE_URL="postgresql://martin@%2Fvar%2Frun%2Fpostgresql/martin" \
#        /home/martin/fm/splitter/target/release/splitter-rs \
#          --source-gpkg <18TB>/lv/latvia_contours.gpkg \
#          --source-table cont_lv_dtm --dest-table contours_lv \
#          --source-epsg 3857 --split-max-points 1000 \
#          --simplify-tolerance 4 --commit-interval 1000 --drop-existing
#
# TOLERANCE 4, NOT THE 2 THE OTHER COUNTRIES USE: the geometry is in projected
# metres, so 4 here is the 2.18 ground m that Estonia's 2 buys. Passing 2 would
# simplify half as hard as the rest of the map and load a denser table.
#
# --source-epsg wants an SRID present in the local spatial_ref_sys, which 3857
# is; the LAEA countries needed a 9900xx entry first.
#
# The URL above is the UNIX SOCKET form, which peer-authenticates and needs no
# password. splitter-rs uses rust-postgres, which reads neither $PGPASSWORD nor
# ~/.pgpass, so a TCP URL would need the password inline.
#
# RESTORING ONTO fm5 — TWO TRAPS, BOTH MET IN PRODUCTION:
#
#   1. RUN pg_restore AS `freemap`, NOT AS postgres. `--no-owner` does not mean
#      "keep the owner", it means "give it to the restoring role". Restoring as
#      the postgres superuser produces a table owned by postgres with no ACL,
#      the renderer connects as `freemap`, and EVERY contour query fails with
#      permission denied — rendering breaks with no error in the journal.
#
#   2. PASS THE TABLESPACE. fm5 keeps contours in `contours_ts`, and
#      --no-tablespaces (needed because the dump carries this box's osm_ext,
#      which does not exist there) silently drops the table onto pg_default.
#
#      pg_dump "postgresql://martin@%2Fvar%2Frun%2Fpostgresql/martin" \
#        --format=custom --compress=zstd --no-owner --no-privileges \
#        --table=public.contours_lv --file=contours_lv.dump
#      scp contours_lv.dump fm5:/tmp/
#      # on fm5:
#      sudo -u freemap env PGOPTIONS='-c default_tablespace=contours_ts' \
#        pg_restore --dbname=freemap --no-owner --no-privileges \
#        --no-tablespaces --single-transaction /tmp/contours_lv.dump
#
#   Verify before declaring it live — row counts prove nothing about whether the
#   renderer can read it:
#       SET ROLE freemap; SELECT count(*) FROM contours_lv WHERE ...;
#       curl http://127.0.0.1:4000/<z>/<x>/<y>

# Resumable: the VRT, consolidated raster and GPKG are each skipped if present.
#
# If the source tiles change under a re-run, delete the VRT and the
# consolidated raster too — both are skipped on existence.
#
# Run via:
#   nice ~/miniforge3/bin/conda run --no-capture-output -n geo nu ~/fm/freemap-outdoor-map/scripts/contours-lv.nu

use lib/gdal.nu
use lib/contours.nu

# ── Configuration ─────────────────────────────────────────────────────────────

const DATA_DIR = "/mnt/osm/lv"
const SRC_DIR  = "/mnt/osm/lv/smooth2m"
const EPSG     = "EPSG:3857"

gdal require-proj $EPSG "contours-lv.nu"

let DRIVE = (gdal find-drive)
print $"==> drive: ($DRIVE)"

contours run {
    code:         "lv"
    data_dir:     $DATA_DIR
    src_dir:      $SRC_DIR
    vrt:          $"($DATA_DIR)/latvia_dem.vrt"
    dem_tif:      $"($DRIVE)/lv/latvia_dem.tif"
    gpkg:         $"($DRIVE)/lv/latvia_contours.gpkg"
    table:        "cont_lv_dtm"                 # layer name inside the GPKG
    height_col:   "height"
    nodata:       "-2147483648"                 # see header
    epsg:         $EPSG
    interval:     5                             # m — see header
    off_interval: 5                             # 72 levels; one pass, as Estonia's 66
    parallel_off: 3                             # concurrent gdal_contour passes
    cachemax_mb:  2048                          # per process
}
