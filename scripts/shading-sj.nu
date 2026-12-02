#!/usr/bin/env nu

# Hillshading for Svalbard from the ArcticDEM v4.1 2 m mosaic. ONE mosaic in
# EPSG:3413, the CRS the mosaic ships in, so unlike the NPI source there is no
# zone seam to place and no second build.
#
# ZOOM 13, as for the NPI source. Mercator metres shrink by cos(lat), so at
# 78 N z13's 19.11 Mercator m is 3.97 ground m. That is coarser than the 2 m
# source, and deliberately: z14 (1.99 m, the source's own posting) was rendered
# side by side at all six sites and is hardly distinguishable, for 4x the tiles.
#
# HEIGHTS ARE ORTHOMETRIC HERE, and that is the one thing this source does not
# ship. The mosaic is ellipsoidal (EPSG:3413+4979); download-sj-arcticdem.sh
# warps every tile to EPSG:3413+3855 against the EGM2008 grid. The undulation
# runs -26.4 m over Austfonna to -34.0 m over Isfjorden, so a constant offset
# would tilt the archipelago by 8 m and a grid is the only correct fix.
#
# THE 2 m POSTING IS NOT 2 GROUND m, but nearly. EPSG:3413 is true to scale at
# 70 N; at 78 N the factor is 0.981, so a pixel is 2.04 ground m. Below the
# noise of everything else here.
#
# WINDOWS ARE 5000 px, NOT THE USUAL ~2500. step 10000 at 2 m, because the
# pinned grid spans the whole 650 x 600 km bounding box of the archipelago and
# only ~16% of it is land: a smaller step multiplies empty windows, which cost
# 0.5 s each to prove empty. 4154 windows, ~3500 of them sea.
#
# NODATA IS -9999, as the mosaic declares it.
#
# THE CONTOUR DEM IS 5 m, NOT THE SOURCE'S 2 m. dem_tr feeds smooth2m, which is
# the only thing contours-sj.nu reads; the hillshade is computed on the 2 m
# window regardless. A 10 m interval gains nothing from 2 m posting, and 2 m
# would make the consolidated contour raster a 97 Gpx bounding box.
#
# THE SEA IS A DITHERED SURFACE AROUND ZERO, not nodata and not flat 0.0:
# measured over a 2000 px open-water window, min -0.021 m, max +0.017 m,
# sd 0.006, no nodata and not one pixel at exactly 0. So unlike NPI -- whose
# sea was exactly 0.0 and therefore had no crossing -- the 0 m level would cut
# this dither everywhere and ring the whole ocean. contours-sj.nu masks it with
# valid_range instead, which costs the 0 m coastline NPI drew.
#
# NO VOID FILL IS NEEDED AND NONE OF THE NPI STALENESS APPLIES. ArcticDEM is
# 2016-2022 imagery, so Austfonna carries the Basin-3 surge the NPI model
# predates, and the chevron artifact over Lomonosovfonna -- which is in NPI's
# raw delivery, not in our processing -- is absent.
#
# Run via:
#   nice ~/miniforge3/bin/conda run --no-capture-output -n geo nu ~/fm/freemap-outdoor-map/scripts/shading-sj.nu

use lib/gdal.nu
use lib/shading.nu

const SRC_DIR = "/run/media/martin/18TB/sj_ad/dem"
const EPSG    = "EPSG:3413"

# Pinned grid origin: round numbers BELOW the data, never derived from the
# extent -- deriving it was the Belgium trap. Data starts at x 899900,
# y -750100. Note y is NEGATIVE here: Svalbard sits below the 3413 origin.
const X0 = 880000
const Y0 = -760000

gdal require-proj $EPSG "shading-sj.nu"

let DRIVE = (gdal find-drive)
print $"==> drive: ($DRIVE)"

let out_dir = $"($DRIVE)/sj"
mkdir $out_dir

# Uniform 25100 px tiles on a 50 km grid, so no resolution ordering is needed.
let tiles = (glob $"($SRC_DIR)/*_egm2008.tif" | sort)
if ($tiles | is-empty) {
    error make {msg: $"no tiles in ($SRC_DIR) — run download-sj-arcticdem.sh first"}
}

let vrt = $"($out_dir)/sj_ad.vrt"
let idx = $"($out_dir)/sj_ad.txt"
$tiles | str join "\n" | save -f $idx
(gdalbuildvrt -q -vrtnodata "-9999" -input_file_list $idx $vrt o> /dev/null)
print $"==> ($tiles | length) ArcticDEM tiles -> ($vrt)"

let data_root = "/mnt/osm/sj"

shading run {
    code:      "sj"
    src:       $vrt
    unscale:   false                      # Float32 metres
    data_root: $data_root
    tiles_dir: $"($data_root)/tiles"
    out_tif:   $"($out_dir)/sj-shading.tif"
    nodata:    "-9999"
    zoom:      13                         # see header
    parallel:  8                          # 5000 px windows; 10 would crowd /dev/shm
    tmpdir:    "/dev/shm"
    step:      10000                      # m; 5000 px at 2 m — see header
    collar:    100                         # 50 px of context for an 11 px filter
    crop:      3
    clamp:     true                        # VRT extent is not step-aligned
    fill_md:   5
    dem_tr:    5                           # m; 10 m contours gain nothing from 2 m — see header
    smooth:    {filter: 11, norm_diff: 16, num_iter: 6, max_diff: 6}
    prefilter: null

    grid:      {kind: "pinned", x0: $X0, y0: $Y0, id_width: 3}
}
