#!/usr/bin/env nu

# Contours for Svalbard from the 5 m smoothed DEM that shading-sj.nu left
# behind. Port of contours-is.nu. Two runs, one per UTM zone, because the
# delivery is split across two CRS.
#
# Output: <18TB>/sj/sj33_contours.gpkg (EPSG:25833)
#         <18TB>/sj/sj35_contours.gpkg (EPSG:25835)
#
# Must come from the smoothed DEM: /mnt/osm/sj{33,35}/smooth2m is the
# feature-preserving-smoothed window at 5 m in its own UTM zone. If either is
# empty, run shading-sj.nu first.
#
# INTERVAL 10 m, as everywhere except the Netherlands. Zone 33 runs to about
# 1265 m in these tiles and Newtontoppen is 1713 m, so the range is ordinary.
#
# NODATA IS -3.402823e+38, inherited from the NPI GeoTIFFs and carried through
# smooth2m untouched — shading.nu deliberately does not relabel it, so this has
# to match what the tiles declare. Note it is NOT Iceland's -3.4028235e+38.
#
# THE SEA IS A SURFACE HERE, NOT A HOLE, AND THAT IS THE ONE REAL HAZARD.
# NPI encode open water as elevation exactly 0.0 rather than nodata, so unlike
# Iceland there is a real 0 m plane covering every fjord and the open ocean.
# Smoothing dithers it: the consolidated zone-33 DEM runs to -1.76 m. That is
# nowhere near the -10 m level, so no sub-zero contours should appear at all —
# but the 0 m level sits inside the dither, so count what comes out before
# trusting it. A perfectly flat 0.0 region has no crossing and yields nothing;
# the coastal band, where smoothing pulled land down across the boundary, is
# where spurious rings would be.
#
# MEASURED, AND THE SEA COSTS NOTHING. Zone 33: 175803 features, 0 below zero,
# max 1710 m against Newtontoppen's 1713 m. Zone 35: 40529 features, 0 below
# zero, max 800 m. The dither never reaches -10, so unlike Iceland there is
# NOTHING TO DELETE after the load.
#
# THE 0 m LEVEL IS COASTLINE, NOT NOISE, AND IS KEPT. Zone 33 draws 5135
# features there totalling 12002 km, about 5x the published 3587 km for the
# archipelago -- which is the coastline paradox at 5 m, not sea dither: the
# longest single feature runs 642.7 km, 136 exceed 10 km, and everything under
# 200 m is 1.13% of total length (skerries, mostly real).
#
# ── HANDOFF TO POSTGIS ────────────────────────────────────────────────────────
#
# Both zones load into ONE table. Run splitter-rs once per zone, the second
# WITHOUT --drop-existing or it discards the first:
#
#      DATABASE_URL="postgresql://martin@%2Fvar%2Frun%2Fpostgresql/martin" \
#        /home/martin/fm/splitter/target/release/splitter-rs \
#          --source-gpkg <18TB>/sj/sj33_contours.gpkg \
#          --source-table cont_sj33_dtm --dest-table contours_sj \
#          --source-epsg 25833 --split-max-points 1000 \
#          --simplify-tolerance 2 --commit-interval 1000 --drop-existing
#
#      # then zone 35, --source-epsg 25835, NO --drop-existing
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
#        --no-tablespaces --single-transaction /tmp/contours_sj33.dump
#
#   3. ONE TABLE PER HILLSHADING CODE, AND TWO SEPARATE ENV LISTS. The renderer
#      looks for contours_<code>, so the zones load into contours_sj33 and
#      contours_sj35, not one merged table. Adding the code to
#      MAPRENDER_HILLSHADING_HIERARCHY turns on SHADING ONLY --
#      MAPRENDER_CONTOUR_COUNTRIES is a separate list and must get the code too,
#      before the `_` fallback that ends it. Miss it and X-Attribution shows
#      `ssj33` with no `csj33`, with nothing logged.
#
# Resumable: the VRT, consolidated raster and GPKG are each skipped if present.
#
# If the source tiles change under a re-run, delete the VRT and the
# consolidated raster too — both are skipped on existence.
#
# Run via:
#   nice ~/miniforge3/bin/conda run --no-capture-output -n geo nu ~/fm/freemap-outdoor-map/scripts/contours-sj.nu

use lib/gdal.nu
use lib/contours.nu

const ZONES = [
    {zone: "33", epsg: "EPSG:25833"}
    {zone: "35", epsg: "EPSG:25835"}
]

let DRIVE = (gdal find-drive)
print $"==> drive: ($DRIVE)"

for z in $ZONES {
    gdal require-proj $z.epsg "contours-sj.nu"

    let data_dir = $"/mnt/osm/sj($z.zone)"
    let src_dir  = $"($data_dir)/smooth2m"
    if (glob $"($src_dir)/*.tif" | is-empty) {
        error make {msg: $"($src_dir) is empty — run shading-sj.nu first"}
    }

    print $"==> zone ($z.zone) \(($z.epsg)\)"
    contours run {
        code:         $"sj($z.zone)"
        data_dir:     $data_dir
        src_dir:      $src_dir
        vrt:          $"($data_dir)/sj($z.zone)_dem_5m.vrt"
        dem_tif:      $"($DRIVE)/sj/sj($z.zone)_dem_5m.tif"
        gpkg:         $"($DRIVE)/sj/sj($z.zone)_contours.gpkg"
        table:        $"cont_sj($z.zone)_dtm"      # layer name inside the GPKG
        height_col:   "height"
        nodata:       "-3.402823e+38"
        epsg:         $z.epsg
        interval:     10
        off_interval: 10                           # one pass
        parallel_off: 1
        cachemax_mb:  4096
    }
}
