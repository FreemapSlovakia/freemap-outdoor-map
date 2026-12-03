#!/usr/bin/env nu

# Zoom samples for Hungary, from GEM-15 v1.1.0 at 15 m.
#
# THE QUESTION IS NARROWER THAN USUAL. Every other country here samples a LiDAR
# source far finer than any zoom would render, so the choice is "how much of the
# source do we keep". Here the source is 15 m and the candidates bracket it:
# z12 is 25.8 m at this latitude, z13 is 12.9 m, z14 is 6.45 m. So z13 is the
# first zoom that does not throw source away, and z14 cannot add information —
# it can only avoid losing some in resampling, at 4x the pixels. The samples are
# to see whether that 4x buys anything a viewer notices.
#
# Sites span the range deliberately: the karst plateau is the fine-detail case
# (dolines are the smallest real features in the country), the Danube Bend and
# Kekes are the steep cases, and Hortobagy is the floor — if z13 and z14 are
# indistinguishable on the plateau they are indistinguishable everywhere.
#
# Run via:
#   nice ~/miniforge3/bin/conda run --no-capture-output -n geo nu ~/fm/freemap-outdoor-map/scripts/sample-zoom-hu.nu

use lib/gdal.nu
use lib/zoomsample.nu

const EPSG = "EPSG:23700"

gdal require-proj $EPSG "sample-zoom-hu.nu"

zoomsample run {
    code:      "hu"
    src_vrt:   "/mnt/osm/hu/hu_dtm.tif"
    out_dir:   "/mnt/osm/hu/zoom-sample-filled"
    epsg:      $EPSG
    nodata:    "nan"
    zooms:     [12 13 14]
    win_m:     7000                                # 467 px at the source's 15 m
    collar:    150                                 # 10 px of context for the smoother
    crop:      3
    crop_off:  600
    crop_m:    5800                                # 900 px at z14, so the finest zoom is 1:1
    png_px:    900
    smooth:    null                                # as shading-hu.nu: nothing to smooth
    fill_md:   5
    area_km2:  93030                               # Hungary
    lat_min:   45.74
    lat_max:   48.59

    sites: [
        {name: "bukk-dolines",  lat: 48.08700, lon: 20.49000,
         note: "Bukk plateau karst — dolines are the smallest real terrain features in Hungary"}
        {name: "istallosko",    lat: 48.06970, lon: 20.43500,
         note: "Istallos-ko and the Szalajka valley — steep forested slopes, 959 m"}
        {name: "kekes",         lat: 47.87830, lon: 20.01060,
         note: "Kekes, the high point at 1014 m — Matra's steepest ground"}
        {name: "dunakanyar",    lat: 47.79000, lon: 18.98000,
         note: "Danube Bend at Visegrad — the sharpest relief in the country"}
        {name: "badacsony",     lat: 46.79500, lon: 17.49000,
         note: "Badacsony — a basalt butte over Balaton, abrupt small-scale relief"}
        {name: "zemplen",       lat: 48.45000, lon: 21.45000,
         note: "Zemplen hills — typical Hungarian mid-mountain"}
        {name: "hortobagy",     lat: 47.58000, lon: 21.00000,
         note: "Hortobagy puszta — the flat floor, where any zoom should look the same"}
    ]
}
