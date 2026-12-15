#!/usr/bin/env nu

# Generate shaded relief for Latvia from the LGIA open ALS, class 2 ground.
# Port of shading-ee.nu, the closest analogue: a flat Baltic country whose
# lidar this pipeline already handles. What differs is the source grid.
#
# THE SOURCE IS ALREADY EPSG:3857, AT z18 — unique in this repo. laz2geotiff
#   rendered the point cloud straight onto the XYZ grid, so there is no national
#   CRS and no reprojection anywhere below. The consequence is easy to miss:
#   every metre in this config is a PROJECTED metre, and at Latvia's 56.9 N
#   mercator inflates by 1.831x, so a projected metre is 0.55 m of ground.
#   `step`, `collar` and `dem_tr` are all scaled for that; do not copy them from
#   a country on a true-metre national CRS.
#
# ZOOM=17. sample-zoom-lv.nu, as a share of pixels more than 5/255 from a native
#   z18 render, smoothed:
#
#     Kuldiga forest        6.12% at z16 -> 1.69% at z17
#     Gaizinkalns           3.67%        -> 3.29%
#     Gauja, Sigulda        3.18%        -> 2.37%
#     Lielais Liepukalns    2.52%        -> 0.05%
#     Jurmala dunes         1.72%        -> 1.23%
#     Lubans bog            0.09%        -> 0.05%
#
#   z16 leaves Kuldiga at 6.12% against the ~2% the rest of the series meets,
#   which is a resolution argument rather than a relief one: the z16 countries
#   are 1 m sources and this is 0.33 m. z17 also puts `filter 11` at 7.2 m of
#   ground, nearest to the 11 m those smoothing settings were tuned for.
#   Slovakia and Czechia, the only z18 elevation sources here, likewise render
#   their shading at z17.
#
# CUT THE WINDOWS AT z17, NOT z18. Smoothing (step 2) and the three hillshades
#   (step 5) run at SOURCE resolution and only step 7 warps to the target zoom,
#   so feeding filled2 directly would put `filter 11` at 3.6 ground m, a third
#   of the tuned span, and do four times the smoothing and hillshading work for
#   detail the warp then averages away.
#
#   A z17 VRT DOES THAT, NOT A 130 GB COPY. The decimation is exactly 2:1 on the
#   same grid, so `gdalbuildvrt -tr -r average` is right by construction and the
#   reads cost one extra average per window. Checked against an explicit warp of
#   the same window: 2,501,331 of 2,808,976 pixels identical, max difference one
#   2 mm unit. Materialising it instead read 526 GB to write 130 GB at 1.9 GB
#   per 11 minutes — half a day before a single window rendered.
#
# STEP IS ONE z13 TILE, 4096 px. build-lv-dtm.sh used --block-zoom 13, so each
#   window maps onto exactly one source block and the cut never straddles two.
#
# dem_tr 4 IS 2.18 GROUND METRES, the closest match to the 2 m the other 1 m
#   sources hand the contour pipeline. dem_tr 2 would be 1.09 ground m and take
#   smooth2m from 33 GiB to about 130.
#
# TODO: 4 does not divide STEP (4891.9698 / 4 = 1222.99), so no two smooth2m
#   tiles share a 4 m grid and gdalbuildvrt floors each one into place --
#   GDAL ignores a fractional DstRect rather than resampling it. Measured in
#   latvia_dem.vrt: every tile displaced from its true position, median 2.1 m,
#   max 4.0 m (2.18 ground m), with a whole-pixel jog at 3 column and 1 row
#   seams. Vertical consequence on the steepest ground is small (median 0.03 m,
#   max 0.62 m over 120 points at Kuldiga, Gaizinkalns and Sigulda), so the
#   deployed contours stand. The fix is dem_tr: (4 * $PX17) -- 4.777 projected
#   m, 2.61 ground m -- which makes STEP / dem_tr exactly 1024 and every origin
#   a whole multiple. It needs the whole shading pass re-run: smooth2m is a
#   by-product of it, and the window tiles would all have to be dropped first.
#
# UNSCALE, AND NODATA IS THE Int32 SENTINEL. Heights are Int32 in 2 mm steps, so
#   the windows need -unscale to carry real metres into gdaldem and the smoother.
#   -unscale leaves nodata at -2147483648, so that is what the tiles declare and
#   what contours-lv.nu must read; see the step 4 note in lib/shading.nu.
#
# THERE IS NO SEA TO MASK. Class 2 ground over land only, and the fill passes did
#   not reach the water: 713,920 sampled valid pixels contain no exact zero, so
#   0.00 is not a shoreline clamp here the way it is in Estonia and Denmark.
#   Do not add a mask.
#
# PREDICTOR=1 on the window DEM is LOAD-BEARING — feature-preserving-smoothing
#   does I/O via `wbgeotiff`, which ignores the TIFF Predictor tag (317) and
#   decodes PREDICTOR=2/3 float data as garbage (+/-Inf) WITHOUT erroring.
#
# ALWAYS RUN VIA `conda run -n geo`, never with the env's bin on PATH — that
#   leaves PROJ_DATA unset, degrades every CRS to ENGCRS["unnamed"], and the
#   warp fails hours in with "Cannot find coordinate operations".
#
# Run via:
#   nice ~/miniforge3/bin/conda run --no-capture-output -n geo nu ~/fm/freemap-outdoor-map/scripts/shading-lv.nu

use lib/gdal.nu
use lib/shading.nu

# ── Configuration ─────────────────────────────────────────────────────────────

const SRC_VRT   = "/mnt/osm/lv/filled2.vrt"      # z18, Int32 2 mm, EPSG:3857
const DATA_ROOT = "/mnt/osm/lv"                  # smooth2m/, failed/ on NVMe
const EPSG      = "EPSG:3857"

# One z17 pixel and one z13 tile, in projected metres. Derived here rather than
# written as decimals so the grid cannot drift from the XYZ definition.
const R         = 20037508.342789244
const PX17      = (2 * $R / 256 / (2 ** 17))     # 1.194328566955879
const STEP      = (2 * $R / (2 ** 13))           # one z13 tile = 4096 px at z17

let DRIVE = (gdal find-drive)
print $"==> drive: ($DRIVE)"

gdal require-proj $EPSG "shading-lv.nu"

if not ($SRC_VRT | path exists) {
    error make {msg: $"($SRC_VRT) is missing — run /mnt/osm/lv/fill-lv.sh first"}
}

# ── Source preparation: the z17 view ──────────────────────────────────────────

let src_z17 = $"($DATA_ROOT)/filled2_z17.vrt"

# Existence alone decides, and the view freezes the source geometry: if
# build-lv-dtm.sh is re-run and filled2.vrt comes back with a different extent,
# delete this file or the new coverage is read away with no error.
if not ($src_z17 | path exists) {
    print $"==> building the z17 view of ($SRC_VRT)"
    let tmp = $"($src_z17).part"
    rm -f $tmp
    gdalbuildvrt -q -overwrite -tr $PX17 $PX17 -r average $tmp $SRC_VRT
    mv $tmp $src_z17
}
print $"==> z17 source: ($src_z17)"

# ── Render ────────────────────────────────────────────────────────────────────

shading run {
    code:      "lv"
    src:       $src_z17
    unscale:   true                              # Int32 heights in 2 mm steps
    data_root: $DATA_ROOT                        # smooth2m/, 33 GB compressed
    # TILES GO TO THE 18TB, NOT THE NVMe. /mnt/osm carries the osm_ext
    # tablespace, and 16,600 windows of 4096 px RGBA is ~75 GB.
    tiles_dir: $"($DRIVE)/lv/tiles"
    out_tif:   $"($DRIVE)/lv/shading.tif"
    nodata:    "-2147483648"                     # the Int32 sentinel — see header
    zoom:      17                                # MEASURED across six sites — see header
    parallel:  12                                # 16.8 Mpx windows on 24 cores
    tmpdir:    "/dev/shm"
    step:      $STEP                             # projected m; one z13 block, 4096 px
    collar:    8                                 # projected m; ~7 px, as Estonia's 6
    crop:      3
    clamp:     true                              # single raster, extent not step-aligned
    fill_md:   5                                 # px
    dem_tr:    4                                 # projected m = 2.18 ground m — see header
    smooth:    {filter: 11, norm_diff: 16, num_iter: 6, max_diff: 6}
    prefilter: null

    # A z13 corner, so the window grid is the block grid. The extent's own
    # corner (2333469.599490, 7489605.779495) is already one; this pin is 4
    # tiles west and 2 south of it, which is why ids start at c004r022.
    # Deriving it from the extent was the Belgium trap: every window id moves
    # and a resumable run restarts from nothing.
    grid:      {kind: "pinned", x0: 2313901.720249, y0: 7479821.839874, id_width: 3}
}
