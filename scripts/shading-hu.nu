#!/usr/bin/env nu

# Hillshading for Hungary from GEM-15 v1.1.0 at 15 m, voids filled from
# Copernicus GLO-30. The input is built outside this repo, by
# /mnt/osm/gem15/build-gem15.sh (per-tile cutline warps) and then
# fill-voids-from-glo30.py.
#
# THE FIRST COUNTRY NOT BUILT FROM A NATIONAL SOURCE. Hungary publishes no open
# LiDAR. GEM-15 is Google's global 15 m model derived from sub-metre optical
# stereo, CC BY 4.0, validated 2026-12-03 against Slovakia's 1 m DMR5 over the
# forested Silica karst in Slovensky kras, chosen as the twin of Bukk:
#
#     source       bias     RMSE   slope-field r   detail std
#     lidar truth     —        —               —        1.476
#     GEM-15      +0.29 m   2.43 m          0.941        1.039
#     GEDTM30     +1.74 m   5.12 m          0.842        1.330
#     GLO-30      +9.16 m  12.03 m          0.818        1.364
#
# Half GEDTM30's error under closed canopy, and it puts karst dolines where the
# lidar puts them. Do not judge this by eye against GEDTM30: GEM-15 renders
# SOFTER and scores LOWER on a roughness metric, because GEDTM30's extra texture
# is noise. Only the lidar comparison separates them.
#
# GLO-30 IS THE FILLER, NEVER THE SOURCE. It is a surface model: over Bukk's
# beech forest it sits a median 12.9 m (p90 24 m) above GEM-15's terrain. FABDEM
# would be the better filler and is excluded on licence — CC BY-NC-SA.
#
# WHY THE FILL MATTERS HERE: BALATON. GEM-15's holes are water and steep shadow,
# ~2.3% in alpine windows but only 0.01% over Bukk. Hungary's exception is its
# lakes — Balaton alone is 592 km2, far past anything `fill_md` could close.
# GLO-30 carries a flat water surface at the right level, and the Laplace solve
# on (GEM-15 - GLO-30) re-levels it onto GEM-15's datum, so the join is seamless
# and the EGM96/EGM2008 difference never has to be handled. Measured inside
# Retezat's voids against Sonny's lidar-derived DTM: 6.30 m RMSE, against
# 6.87 m filling from GEDTM30 and 10.54 m from gdal_fillnodata alone. GLO-30
# wins here despite being the worse model overall, because the voids are water
# and steep shadow — over a lake a surface model is the right answer.
#
# ZOOM 13. At 47.5N a z13 pixel is 12.9 m against the source's 15 m — the
# closest match, as z12 would be 25.8 m and throw away half the source.
#
# EOV, NOT UTM. Hungary straddles UTM 33/34, and the hillshade is computed in
# the source CRS before the pipeline warps it to 3857, so a zone seam would land
# in the shading itself. EPSG:23700 covers the country in one piece.
#
# EXTENT IS HUNGARY + 10 km, CUT TO THE POLYGON. The warp takes -cutline on a
# 10 km buffered, 2 km simplified country outline rather than a bounding box:
# that box is 1.9x the country's own area, and the cutline saves it in download,
# disk and render time together. The buffer has to be wide enough that slope at
# the border still has neighbours to compute from, and wide enough to overlap
# the neighbouring mosaics. Overlap is harmless: `hu` sits after at, sk, si and hr
# in MAPRENDER_HILLSHADING_HIERARCHY, so their LiDAR wins wherever it reaches.
#
# NO SMOOTHING, UNLIKE EVERY OTHER COUNTRY HERE — `smooth: null` skips the step.
#
# GEM-15 is already an aggregate of 1 m predictions down to 15 m, so there is no
# acquisition noise for the smoother to remove; what it does here is ADD local
# relief. `--filter` is a kernel in CELLS, so the 11 the LiDAR countries use is
# 11 m on a 1 m source but 165 m on this one, and it flattened the surface into
# facets wide enough to read as coarse pixels under nearest-neighbour.
#
# Measured against that same LiDAR, unfiltered is the most faithful
# surface available: RMSE 2.43 m against 2.90 m for filter 3, and slope-field
# correlation 0.941 against 0.930. It is also the flattest — it understates
# local relief by about 5% where filter 3 overstates it slightly — and that
# trade was judged in QGIS at map scale in favour of fidelity.

# Run via:
#   nice ~/miniforge3/bin/conda run --no-capture-output -n geo nu ~/fm/freemap-outdoor-map/scripts/shading-hu.nu

use lib/gdal.nu
use lib/shading.nu

const EPSG      = "EPSG:23700"
const DATA_ROOT = "/mnt/osm/hu"
const SRC       = "/mnt/osm/hu/hu_dtm_clipped.tif"

gdal require-proj $EPSG "shading-hu.nu"

if not ($SRC | path exists) {
    error make {msg: $"($SRC) is missing — run /mnt/osm/hu/build-hu-gem15.sh first"}
}

shading run {
    code:      "hu"
    src:       $SRC
    unscale:   false                             # Float32 metres, not scaled ints
    data_root: $DATA_ROOT
    tiles_dir: $"($DATA_ROOT)/tiles"
    out_tif:   $"($DATA_ROOT)/hu-shading.tif"
    nodata:    "-9999"
    zoom:      13                                # 12.9 m at 47.5N vs a 15 m source
    parallel:  12
    tmpdir:    "/dev/shm"
    step:      30000                             # m; 2000 px at 15 m
    collar:    150                               # 10 px of context for -compute_edges
    crop:      3
    clamp:     true                              # single raster, extent not step-aligned
    fill_md:   5                                 # px; the lakes are already gone, this is crumbs
    dem_tr:    15                                # m; nothing to gain upsampling a 15 m source
    smooth:    null                              # see header: nothing to smooth
    prefilter: null

    # Pinned, never derived from the extent — deriving it was the Belgium trap.
    # Round origin below the data at x 395700 / y 6105 in EOV.
    grid:      {kind: "pinned", x0: 390000, y0: 0, id_width: 3}
}
