#!/usr/bin/env nu

# Hillshading for Svalbard from the NPI S0 Terrengmodell (5 m). Port of
# shading-is.nu. Produces TWO mosaics, one per UTM zone, because the delivery
# is split across two CRS and a VRT cannot mix them.
#
# ZOOM 13, PICKED ON RENDERED CROPS (sample-zoom-sj.nu, six sites). Mercator
# metres shrink by cos(lat), so at 78 N z13's 19.11 Mercator m is 3.97 ground
# m against a 5 m source -- the grid lands on the data. z12 is 7.9 m, coarser
# than the source, and loses 13.9% of pixels by >5 levels at Alkhornet. z14 is
# 1.99 m, 2.5x oversampled, costs 13 GB against 5 GB, and pays back only at
# Hornsund (6.5%); Alkhornet, the second-roughest site, moves 0.58%.
#
# ALL BLOCKS, RESAMPLED ONTO ONE 5 m GRID, FINER LAST. The delivery mixes 5 m,
# 2.5 m (Longyearbyen, Sveagruva) and 2 m (Bjornoya), and the finer blocks
# OVERLAP the coarser ones. gdalbuildvrt would otherwise average the
# resolutions onto a grid that exists nowhere, so -tr 5 5 is forced and the
# finer blocks are listed last: later VRT sources are drawn over earlier ones,
# so the better data wins where they overlap. BJORNOYA IS DELIVERED ONLY AS
# DTM2 -- drop the finer blocks and the island disappears entirely.
#
# NODATA IS -3.402823e+38, as the GeoTIFFs declare it. Note it is not the
# -3.4028235e+38 Iceland carries; the extra digit matters to gdalbuildvrt.
#
# THE ICE CAPS ARE COMPLETE BUT STALE. Void is 0.00% at all six sampled sites,
# the Lomonosovfonna interior included, so there is nothing to fill. What there
# is instead is age: the imagery is 2008-2012 and the ice has thinned since, so
# glacier shading is smooth and self-consistent but sits too high, and
# Austfonna predates the Basin-3 surge that advanced its front from 2012. Same
# call as Iceland's glaciers: drawn, not masked.
#
# THE ZONE SEAM FALLS IN WATER. Zone 33 is Spitsbergen and Bjornoya, zone 35 is
# Nordaustlandet, Kong Karls Land, Kvitoya and Hopen, and Hinlopen Strait runs
# between them -- so the two mosaics abut across sea, not across terrain.
#
# Run via:
#   nice ~/miniforge3/bin/conda run --no-capture-output -n geo nu ~/fm/freemap-outdoor-map/scripts/shading-sj.nu

use lib/gdal.nu
use lib/shading.nu

const SRC_ROOT = "/run/media/martin/18TB/sj"

# Pinned grid origins: round numbers BELOW each zone's data, never derived from
# the extent -- deriving it was the Belgium trap.
#   zone 33 data starts at x 391767.5 / y 8252997.5
#   zone 35 data starts at x 319902.5 / y 8484382.5
const ZONES = [
    {zone: "33", epsg: "EPSG:25833", x0: 340000, y0: 8240000}
    {zone: "35", epsg: "EPSG:25835", x0: 300000, y0: 8480000}
]

let DRIVE = (gdal find-drive)
print $"==> drive: ($DRIVE)"

for z in $ZONES {
    gdal require-proj $z.epsg "shading-sj.nu"

    let src_dir = $"($SRC_ROOT)/dtm($z.zone)"
    let out_dir = $"($DRIVE)/sj"
    mkdir $out_dir

    # Coarse first, finer last: later VRT sources win the overlap.
    let coarse = (glob $"($src_dir)/NP_S0_DTM5_*.tif" | sort)
    let fine   = (glob $"($src_dir)/NP_S0_DTM2*.tif" | sort)
    let tiles  = ($coarse | append $fine)
    if ($tiles | is-empty) {
        error make {msg: $"no tiles in ($src_dir) — run download-sj.nu first"}
    }

    let vrt = $"($out_dir)/sj($z.zone)_dtm5.vrt"
    let idx = $"($out_dir)/sj($z.zone)_dtm5.txt"
    $tiles | str join "\n" | save -f $idx
    (gdalbuildvrt -resolution user -tr 5 5 -vrtnodata "-3.402823e+38"
       -input_file_list $idx $vrt o> /dev/null)
    print $"==> zone ($z.zone): ($coarse | length) DTM5 + ($fine | length) finer -> ($vrt)"

    let data_root = $"/mnt/osm/sj($z.zone)"

    shading run {
        code:      $"sj($z.zone)"
        src:       $vrt
        unscale:   false                      # Float32 metres
        data_root: $data_root
        tiles_dir: $"($data_root)/tiles"
        out_tif:   $"($out_dir)/sj($z.zone)-shading.tif"
        nodata:    "-3.402823e+38"
        zoom:      13                         # see header — picked on rendered crops
        parallel:  10
        tmpdir:    "/dev/shm"
        step:      20000                      # m; 4000 px at 5 m
        collar:    100                        # 20 px of context for an 11 px filter
        crop:      3
        clamp:     true                       # VRT extent is not step-aligned
        fill_md:   5
        dem_tr:    5                          # m; nothing to gain upsampling a 5 m source
        smooth:    {filter: 11, norm_diff: 16, num_iter: 6, max_diff: 6}
        prefilter: null

        grid:      {kind: "pinned", x0: $z.x0, y0: $z.y0, id_width: 3}
    }
}
