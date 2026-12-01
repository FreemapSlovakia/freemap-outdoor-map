#!/usr/bin/env nu

# Pick the zoom for Svalbard (NPI S0 Terrengmodell, 5 m) from rendered crops
# rather than by analogy with Iceland.
#
# ZONE 33 ONLY. The archipelago is delivered in EPSG:25833 (Spitsbergen,
# Bjornoya) and EPSG:25835 (Nordaustlandet and the eastern islands), and a VRT
# cannot mix CRS. Zone 33 carries Spitsbergen, which is where the relief and
# all the settlements are, so the zoom is chosen there and applied to both.
#
# DTM5 TILES ONLY, AND THAT MATTERS. The delivery also holds 2.5 m blocks over
# Longyearbyen and Sveagruva and a 2 m block over Bjornoya, and they OVERLAP
# the 5 m blocks beneath them. gdalbuildvrt would average the two resolutions
# and every sample would be measured on a grid that exists nowhere. The VRT
# below is therefore built from NP_S0_DTM5_*_33.tif alone. Bjornoya and the
# town blocks need their own decision; they are not this script's question.
#
# WHY 12-14. Mercator metres shrink by cos(lat), and at 78 N that is 0.208, so
# z13's 19.11 Mercator m is 3.97 ground m against a 5 m source -- the natural
# target. z12 is 7.9 m (coarser than the source) and z14 is 1.99 m (2.5x
# oversampled). The answer should be z13; this is here to show it.
#
# Run via:
#   nice ~/miniforge3/bin/conda run --no-capture-output -n geo nu ~/fm/freemap-outdoor-map/scripts/sample-zoom-sj.nu

use lib/gdal.nu
use lib/zoomsample.nu

const EPSG    = "EPSG:25833"                 # ETRS89 / UTM 33N
const SRC_DIR = "/run/media/martin/18TB/sj/dtm33"

gdal require-proj $EPSG "sample-zoom-sj.nu"

let DRIVE = (gdal find-drive)
let OUT   = $"($DRIVE)/sj/zoom-sample"
mkdir $OUT

# 5 m tiles only — see the header.
let tifs = (glob $"($SRC_DIR)/NP_S0_DTM5_*_33.tif")
if ($tifs | is-empty) {
    error make {msg: $"no DTM5 _33 tiles in ($SRC_DIR) — run download-sj.nu first"}
}
print $"==> ($tifs | length) DTM5 zone-33 tiles"

let VRT = $"($OUT)/sj33_dtm5.vrt"
let idx = $"($OUT)/sj33_dtm5.txt"
$tifs | str join "\n" | save -f $idx
(gdalbuildvrt -vrtnodata "-3.402823e+38" -input_file_list $idx $VRT o> /dev/null)

zoomsample run {
    code:      "sj"
    src_dir:   ""                            # unused: src_vrt is given
    src_vrt:   $VRT
    unscale:   false                         # Float32 metres
    out_dir:   $OUT
    epsg:      $EPSG
    nodata:    "-3.402823e+38"
    zooms:     [12 13 14]
    win_m:     4000
    collar:    100                           # 20 px at 5 m, enough for an 11 px filter
    crop:      3
    crop_off:  800
    crop_m:    2400
    png_px:    900
    smooth:    {filter: 11, norm_diff: 16, num_iter: 6, max_diff: 6}
    fill_md:   5
    area_km2:  61022                         # whole archipelago, both zones
    lat_min:   76.45
    lat_max:   80.10

    sites: [
        {name: "hornsund",    lat: 76.90000, lon: 16.10000,
         note: "South of Hornsund — roughest of ten candidates probed, 1027 m of relief"}
        {name: "alkhornet",   lat: 78.22500, lon: 13.80000,
         note: "Alkhornet, mouth of Isfjorden — sea cliffs straight out of the water"}
        {name: "adventdalen", lat: 78.20000, lon: 15.75000,
         note: "Adventdalen above Longyearbyen — dissected plateau edges and gullies"}
        {name: "trollsteinen", lat: 78.14000, lon: 15.70000,
         note: "Trollsteinen / Larsbreen — glacier-cut cirque walls"}
        {name: "lomonosovfonna", lat: 78.85000, lon: 17.40000,
         note: "Lomonosovfonna ice cap interior — the weak case: featureless snow in stereo"}
        {name: "kapplinne",   lat: 78.06000, lon: 13.70000,
         note: "Kapp Linné strandflat — the floor, near-flat coastal plain"}
    ]
}
