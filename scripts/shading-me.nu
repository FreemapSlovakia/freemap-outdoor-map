# Montenegro, shaded from GEM-15 15 m instead of the global GEDTM30 fallback.
#
# NO OPEN NATIONAL DTM. Real 1 pt/m2 national lidar was flown in 2011 with
# Norwegian funding, but only a 5 m grayscale WMS is public, the WCS 404s, and
# release needs an in-person request in Podgorica. The IPA survey finishing in
# 2026 is photogrammetric 5 m and institution-only.
#
# SOURCE IS /mnt/osm/me/me_dtm.tif — GEM-15 v1.1.0 DTM clipped to the country
# plus 10 km, with its voids filled from Copernicus GLO-30. GLO-30 wins in the
# voids despite being the worse model overall, because voids are water and steep
# shadow, where a surface model is what you want.
#
# EPSG:3035 IS THE SOURCE'S OWN GRID, not a national one, because GEM-15 has no
# single CRS to inherit — its tiles are per-tile UTM. LAEA is equal-area, so the
# pixel is not conformal, but the measured anisotropy at 43N is 0.20%: a
# 30 deg slope reads as 30.06 deg, far under one 8-bit shading step.
#
# ZOOM 13 is about 14 m at 43N against a 15 m source. z14 would be pure
# upsampling that cannot add information the source does not carry.
#
# NO SMOOTHING, UNLIKE EVERY OTHER COUNTRY HERE — `smooth: null` skips the step.
# GEM-15 is already 1 m stereo predictions averaged to 15 m, so there is no
# survey noise to take out and the filter only removed real relief.
#
# Max reads 2681.8 m. That is not Montenegro's own summit (Zla Kolata, 2534 m)
# but the Albanian Prokletije inside the 10 km buffer.
use lib/gdal.nu
use lib/shading.nu

const EPSG      = "EPSG:3035"
const DATA_ROOT = "/mnt/osm/me"
const SRC       = "/mnt/osm/me/me_dtm.tif"

gdal require-proj $EPSG "shading-me.nu"

if not ($SRC | path exists) {
    error make {msg: $"($SRC) is missing — run /mnt/osm/gem15/run-small4.sh"}
}

shading run {
    code:      "me"
    src:       $SRC
    unscale:   false                             # Float32 metres, not scaled ints
    data_root: $DATA_ROOT
    tiles_dir: $"($DATA_ROOT)/tiles"
    out_tif:   $"($DATA_ROOT)/me-shading.tif"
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
