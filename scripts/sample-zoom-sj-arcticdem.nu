#!/usr/bin/env nu

# Pick the zoom for Svalbard IF the source were ArcticDEM rather than NPI's
# S0 Terrengmodell. Same six sites as sample-zoom-sj.nu, so the two runs are
# directly comparable; only the source and the zoom range differ.
#
# ARCTICDEM IS 2 m, SO THE RANGE IS 13-15, NOT 12-14. Mercator metres shrink
# by cos(lat): at 78 N z14's 9.55 Mercator m is 1.99 ground m, which is the
# source's own posting. z13 is 3.97 m (coarser than the source) and z15 is
# 0.99 m (2x oversampled).
#
# THE SOURCE IS A VRT OF PRE-CUT WINDOWS, not the mosaic. The v4.1 2 m tiles
# are 25100 px square and live on S3; each site's window was cut once with
# /vsicurl and kept locally, because the sampler reads each window several
# times and range-reading them from S3 every pass is slow for no gain.
#
# EPSG:3413 (NSIDC polar stereographic), which is what the mosaic ships in.
#
# HEIGHTS ARE ELLIPSOIDAL HERE AND THAT IS FINE FOR A ZOOM SAMPLE: a constant
# vertical offset changes no slope and no hillshade. It is NOT fine for the
# elevation API or the pyramid -- measured against NPI the offset is +34.42 m
# (sd 1.60, n=600), matching the EGM2008 undulation of -34.006 m at the same
# point, and it varies 26-34 m across the archipelago, so a real build needs
# the geoid grid rather than a constant.
#
# Run via:
#   nice ~/miniforge3/bin/conda run --no-capture-output -n geo nu ~/fm/freemap-outdoor-map/scripts/sample-zoom-sj-arcticdem.nu

use lib/gdal.nu
use lib/zoomsample.nu

const EPSG = "EPSG:3413"
const VRT  = "/tmp/user/1000/claude-1000/-home-martin-Screenshots-no/03411a8a-dafc-4805-bb77-bc245995e8dd/scratchpad/arcticdem/ad_sites.vrt"

gdal require-proj $EPSG "sample-zoom-sj-arcticdem.nu"

if not ($VRT | path exists) {
    error make {msg: $"($VRT) is missing — cut the site windows from the ArcticDEM mosaic first"}
}

let DRIVE = (gdal find-drive)
let OUT   = $"($DRIVE)/sj/zoom-sample-arcticdem"
mkdir $OUT

zoomsample run {
    code:      "sjad"
    src_dir:   ""                            # unused: src_vrt is given
    src_vrt:   $VRT
    unscale:   false                         # Float32 metres
    out_dir:   $OUT
    epsg:      $EPSG
    nodata:    "-9999"
    zooms:     [13 14 15]
    win_m:     4000
    collar:    100                           # 50 px at 2 m
    crop:      3
    crop_off:  800
    crop_m:    2400
    png_px:    900
    smooth:    {filter: 11, norm_diff: 16, num_iter: 6, max_diff: 6}
    fill_md:   5
    area_km2:  61022
    lat_min:   76.45
    lat_max:   80.10

    sites: [
        {name: "hornsund",    lat: 76.90000, lon: 16.10000,
         note: "South of Hornsund — roughest of ten candidates probed on the NPI source"}
        {name: "alkhornet",   lat: 78.22500, lon: 13.80000,
         note: "Alkhornet, mouth of Isfjorden — sea cliffs straight out of the water"}
        {name: "adventdalen", lat: 78.20000, lon: 15.75000,
         note: "Adventdalen above Longyearbyen — dissected plateau edges and gullies"}
        {name: "trollsteinen", lat: 78.14000, lon: 15.70000,
         note: "Trollsteinen / Larsbreen — glacier-cut cirque walls"}
        {name: "lomonosovfonna", lat: 78.85000, lon: 17.40000,
         note: "Lomonosovfonna ice cap — where the NPI source shows its worst chevrons"}
        {name: "kapplinne",   lat: 78.06000, lon: 13.70000,
         note: "Kapp Linné strandflat — the floor, near-flat coastal plain"}
    ]
}
