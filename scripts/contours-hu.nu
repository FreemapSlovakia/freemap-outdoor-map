#!/usr/bin/env nu

# Contour lines for Hungary from the 15 m DEM tiles shading-hu.nu emits along
# the way. Output: /mnt/osm/hu/hu_contours.gpkg, EPSG:23700.
#
# Must come from the pipeline's own tiles, not from hu_dtm.tif: they are already
# void-filled by its fill_md pass. The tiles carry no smoothing — shading-hu.nu
# runs `smooth: null` — so these contours follow the source surface directly.
# The consolidated DEM is 40.1% NaN, which is the cutline exterior, not holes;
# inside it heights run 41.6 .. 1012.6 m, topping out on Kekes itself.
#
# NODATA IS nan, inherited from hu_dtm.tif and carried through untouched, as
# shading.nu intends. With no `valid_range` the consolidation is a plain
# gdal_translate -a_nodata, so nan never reaches a gdal_calc expression, where
# it would not have evaluated.
#
# NO valid_range. It exists to delete single defective pixels that would
# otherwise ring at every level between themselves and the ground. GEM-15 is
# aggregated from sub-metre stereo and holds no implausible value here, so there
# is nothing for it to remove. Add one if a re-run reports a max above ~1050 m,
# which would be above Kekes and therefore not Hungarian ground.
#
# INTERVAL 10 m, as everywhere except the Netherlands. 40 .. 1010 m is about 97
# levels, and on the Great Plain most of the country carries very
# few lines — which is correct, not a fault: Hortobagy moves 1.6 m across 4 km.
#
# ── HANDOFF TO POSTGIS (local test box) ───────────────────────────────────────
#
#      DATABASE_URL="postgresql://martin@%2Fvar%2Frun%2Fpostgresql/martin" \
#        /home/martin/fm/splitter/target/release/splitter-rs \
#          --source-gpkg /mnt/osm/hu/hu_contours.gpkg \
#          --source-table cont_hu_dtm --dest-table contours_hu \
#          --source-epsg 23700 --split-max-points 1000 \
#          --simplify-tolerance 2 --commit-interval 1000 --drop-existing
#
# NOTE THE COLUMN RENAME: the GPKG carries `height`, splitter-rs lands it as
# `height_m`. A query written against `height` fails with "column does not
# exist".
#
# The URL is the UNIX SOCKET form, which peer-authenticates and needs no
# password; splitter-rs reads neither $PGPASSWORD nor ~/.pgpass. Pass
# --simplify-tolerance explicitly; the default of 1.0 loads a much denser table.
#
# Then add `hu` to MAPRENDER_CONTOUR_COUNTRIES in .env.
#
# Resumable: the VRT, consolidated raster and GPKG are each skipped if present.
# If the source tiles change under a re-run, delete the VRT and the consolidated
# raster too — both are skipped on existence.
#
# Run via:
#   nice ~/miniforge3/bin/conda run --no-capture-output -n geo nu ~/fm/freemap-outdoor-map/scripts/contours-hu.nu

use lib/gdal.nu
use lib/contours.nu

const DATA_DIR = "/mnt/osm/hu"
const SRC_DIR  = "/mnt/osm/hu/smooth2m"
const EPSG     = "EPSG:23700"

gdal require-proj $EPSG "contours-hu.nu"

contours run {
    code:         "hu"
    data_dir:     $DATA_DIR
    src_dir:      $SRC_DIR
    vrt:          $"($DATA_DIR)/hu_dem_15m.vrt"
    dem_tif:      $"($DATA_DIR)/hu_dem_15m.tif"
    gpkg:         $"($DATA_DIR)/hu_contours.gpkg"
    table:        "cont_hu_dtm"              # layer name inside the GPKG
    height_col:   "height"
    nodata:       "nan"
    epsg:         $EPSG
    interval:     10
    off_interval: 10                         # one pass
    parallel_off: 1
    cachemax_mb:  4096
}
