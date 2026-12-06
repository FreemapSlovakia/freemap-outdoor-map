# Bulgaria, shaded from GEM-15 15 m instead of the global GEDTM30 fallback.
#
# NO OPEN NATIONAL DTM AND NO VISIBLE PATH. AGKK sells the national Cifrov 
# model na relefa as paid extracts capped at 5x5 km, with no open licence 
# and no bulk download. Copernicus EEA-10 is licensed out of reach for 
# freemap permanently, which leaves GEM-15 as the best source this country 
# actually has.
#
# SOURCE IS /mnt/osm/bg/bg_dtm.tif — GEM-15 v1.1.0 DTM clipped to the country
# plus 10 km, voids filled from Copernicus GLO-30 and the river corridors the
# solver skips closed by a gdal_fillnodata pass masked to the donor footprint.
#
# EPSG:3035 IS THE SOURCE'S OWN GRID, not a national one, because GEM-15 has no
# single CRS to inherit — its tiles are per-tile UTM. LAEA is equal-area, so the
# pixel is not conformal, but the measured anisotropy at 43N is 0.48%: a
# 30 deg slope reads as 30.14 deg, far under one 8-bit shading step.
#
# NO SMOOTHING, UNLIKE EVERY OTHER COUNTRY HERE — `smooth: null` skips the step.
# GEM-15 is already 1 m stereo predictions averaged to 15 m, so there is no
# survey noise to take out and the filter only removed real relief.
#
# Max reads 2922.8 m against Musala at 2925 m; a 15 m grid averages a sharp summit down.
use lib/gdal.nu
use lib/shading.nu

const EPSG      = "EPSG:3035"
const DATA_ROOT = "/mnt/osm/bg"
const SRC       = "/mnt/osm/bg/bg_dtm.tif"

gdal require-proj $EPSG "shading-bg.nu"

if not ($SRC | path exists) {
    error make {msg: $"($SRC) is missing — run /mnt/osm/gem15/queue-big.sh"}
}

shading run {
    code:      "bg"
    src:       $SRC
    unscale:   false                             # Float32 metres, not scaled ints
    data_root: $DATA_ROOT
    tiles_dir: $"($DATA_ROOT)/tiles"
    out_tif:   $"($DATA_ROOT)/bg-shading.tif"
    nodata:    "-9999"
    zoom:      13
    parallel:  8                                 # the Latvia fill holds the rest
    tmpdir:    "/dev/shm"
    step:      30000                             # m; 2000 px at 15 m
    collar:    150                               # 10 px of context for -compute_edges
    crop:      3
    clamp:     true                              # single raster, extent not step-aligned
    fill_md:   5                                 # px; the big voids are already closed
    dem_tr:    15                                # m; nothing to gain upsampling a 15 m source
    smooth:    null                              # see header: nothing to smooth
    prefilter: null
    grid:      {kind: "pinned", x0: 1500000, y0: 1000000, id_width: 3}
}
