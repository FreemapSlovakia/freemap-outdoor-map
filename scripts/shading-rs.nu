# Serbia, shaded from GEM-15 15 m instead of the global GEDTM30 fallback.
#
# NO OPEN NATIONAL DTM EXISTS AND NONE IS COMING. Lidar covers only ~11% of
# Serbia, the flood plains, and Cl. 156 of the Zakon o drzavnom premeru i
# katastru makes publishing a derived cartographic product conditional on
# discretionary, annually renewable RGZ consent, fine 100k-500k RSD. Buying the
# lidar would not buy the right to publish anything made from it.
#
# SOURCE IS /mnt/osm/rs/rs_dtm.tif — GEM-15 v1.1.0 DTM clipped to the country
# plus 10 km, with its voids filled from Copernicus GLO-30. GLO-30 wins in the
# voids despite being the worse model overall, because voids are water and steep
# shadow, where a surface model is what you want.
#
# EPSG:3035 IS THE SOURCE'S OWN GRID, not a national one, because GEM-15 has no
# single CRS to inherit — its tiles are per-tile UTM. LAEA is equal-area, so the
# pixel is not conformal, but the measured anisotropy at 44N is 0.08%: a 30 deg
# slope reads as 30.02 deg, far under one 8-bit shading step.
#
# ZOOM 13 is 13.8 m at 44N against a 15 m source. z14 would be 6.9 m, pure
# upsampling that cannot add information the source does not carry.
#
# NO SMOOTHING, UNLIKE EVERY OTHER COUNTRY HERE — `smooth: null` skips the step.
# GEM-15 is already 1 m stereo predictions averaged to 15 m, so there is no
# survey noise to take out and the filter only removed real relief.
#
# THE GRID ORIGIN IS SHARED BY EVERY EPSG:3035 GEM-15 COUNTRY and must not be
# moved: window ids are relative to it, so lowering it renames every finished
# tile and a resumable run treats them all as pending. It sits below the whole
# European extent, so adding a country never touches it.
#
# Max comes out at 2163.39 m against Midzor 2169 m; a 15 m grid averages a sharp
# summit down, so reading slightly under the true peak is expected.
use lib/gdal.nu
use lib/shading.nu

const EPSG      = "EPSG:3035"
const DATA_ROOT = "/mnt/osm/rs"
const SRC       = "/mnt/osm/rs/rs_dtm.tif"

gdal require-proj $EPSG "shading-rs.nu"

if not ($SRC | path exists) {
    error make {msg: $"($SRC) is missing — run /mnt/osm/gem15/build-gem15.sh rs then fill-voids-from-glo30.py"}
}

shading run {
    code:      "rs"
    src:       $SRC
    unscale:   false                             # Float32 metres, not scaled ints
    data_root: $DATA_ROOT
    tiles_dir: $"($DATA_ROOT)/tiles"
    out_tif:   $"($DATA_ROOT)/rs-shading.tif"
    nodata:    "-9999"
    zoom:      13
    parallel:  8                                 # the Latvia fill holds the rest
    tmpdir:    "/dev/shm"
    step:      30000                             # m; 2000 px at 15 m
    collar:    150                               # 10 px of context for -compute_edges
    crop:      3
    clamp:     true                              # single raster, extent not step-aligned
    fill_md:   5                                 # px; GLO-30 took the lakes, this is crumbs
    dem_tr:    15                                # m; nothing to gain upsampling a 15 m source
    smooth:    null                              # see header: nothing to smooth
    prefilter: null
    grid:      {kind: "pinned", x0: 1500000, y0: 1000000, id_width: 3}
}
