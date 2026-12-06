#!/usr/bin/env nu

# Pick the zoom for Latvia (LGIA open ALS, class 2 ground) from rendered crops.
#
# THE SOURCE IS ALREADY EPSG:3857 AT z18. laz2geotiff rendered the point cloud
# straight onto the XYZ grid, so there is no national CRS to sample in and no
# reprojection on the way out — unique in this repo. Heights are Int32 in 2 mm
# steps, so `unscale: true`; the VRT carries the <Scale>0.002</Scale> the
# pipeline needs.
#
# WHY 16-18. build-lv-dtm.sh chose z18 for the DTM and recorded why it is finer
# than the survey: 0.33 ground m against 0.62 m mean ground-point spacing, so it
# interpolates more than it measures. z17 is 0.65 ground m — the real spacing —
# and z16 is 1.30 m. Shading at z18 costs 4x z17 for detail that may not exist.
#
# FILTER 11 IS A PIXEL COUNT, so it spans different ground at each zoom: 3.6 m
# at z18, 7.2 m at z17, 14.4 m at z16. Estonia's 11 px over a 1 m source spans
# 11 m, which is the smoothing these settings were tuned for.
#
# Run via:
#   nice ~/miniforge3/bin/conda run --no-capture-output -n geo nu \
#     ~/fm/freemap-outdoor-map/scripts/sample-zoom-lv.nu
#   LV_SMOOTH=0 ... same ... for the unsmoothed pass

use lib/gdal.nu
use lib/zoomsample.nu

const EPSG = "EPSG:3857"
const SRC  = "/mnt/osm/lv/filled2.vrt"

gdal require-proj $EPSG "sample-zoom-lv.nu"

if not ($SRC | path exists) {
    error make {msg: $"($SRC) is missing — run /mnt/osm/lv/fill-lv.sh first"}
}

let smoothing = ($env | get -o LV_SMOOTH | default "1")
let variant   = (if $smoothing == "0" { "unsmoothed" } else { "smoothed" })
let OUT       = $"/run/media/martin/14TB/fmbuild/lv-zoom/($variant)"
mkdir $OUT
print $"==> ($variant) into ($OUT)"

zoomsample run {
    code:      "lv"
    src_dir:   ""                            # unused: src_vrt is given
    src_vrt:   $SRC
    unscale:   true                          # Int32 heights in 2 mm steps
    out_dir:   $OUT
    epsg:      $EPSG
    nodata:    "-2147483648"
    zooms:     [16 17 18]
    win_m:     2500
    collar:    60                            # m; 100 px at z18, 50 at z17
    crop:      3
    crop_off:  625
    crop_m:    1250
    png_px:    1024
    smooth:    (if $smoothing == "0" { null } else { {filter: 11, norm_diff: 16, num_iter: 6, max_diff: 6} })
    fill_md:   5
    area_km2:  64589
    lat_min:   55.67
    lat_max:   58.09

    sites: [
        {name: "gaizinkalns", lat: 56.87130, lon: 25.97390,
         note: "Gaizinkalns, 311.6 m — the country's high point, Vidzeme upland"}
        {name: "gauja",       lat: 57.16000, lon: 24.85000,
         note: "Gauja valley at Sigulda — sandstone cliffs and ravines, the most dissected ground in Latvia"}
        {name: "liepukalns",  lat: 56.16300, lon: 27.34000,
         note: "Lielais Liepukalns, 289 m — Latgale upland, drumlins and kettle holes"}
        {name: "kuldiga",     lat: 56.97000, lon: 21.97000,
         note: "Kurzeme forest near Kuldiga — canopy, where the 12% interpolated surface shows"}
        {name: "jurmala",     lat: 56.97000, lon: 23.60000,
         note: "Coastal dunes west of Jurmala — low relief, fine parallel structure"}
        {name: "lubans",      lat: 56.80000, lon: 26.90000,
         note: "Lubans lowland — drained bog and ditches, the floor"}
    ]
}
