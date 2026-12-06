# Moldova, shaded from GEM-15 15 m instead of the global GEDTM30 fallback.
#
# NO LIDAR ANYWHERE, but a nationally complete 5 m photogrammetric DTM does 
# sit behind an open unauthenticated WCS at geodata.gov.md. Its metadata 
# gives INSPIRE codelist values rather than a licence, and a parallel 
# paid-supply tariff exists, so it is not confirmed usable. GEM-15 holds 
# the ground until it is.
#
# SOURCE IS /mnt/osm/md/md_dtm.tif — GEM-15 v1.1.0 DTM clipped to the country
# plus 10 km, voids filled from Copernicus GLO-30 and the river corridors the
# solver skips closed by a gdal_fillnodata pass masked to the donor footprint.
#
# EPSG:3035 IS THE SOURCE'S OWN GRID, not a national one, because GEM-15 has no
# single CRS to inherit — its tiles are per-tile UTM. LAEA is equal-area, so the
# pixel is not conformal, but the measured anisotropy at 47N is 1.12%: a
# 30 deg slope reads as 30.34 deg, far under one 8-bit shading step.
#
# NO SMOOTHING, UNLIKE EVERY OTHER COUNTRY HERE — `smooth: null` skips the step.
# GEM-15 is already 1 m stereo predictions averaged to 15 m, so there is no
# survey noise to take out and the filter only removed real relief.
#
# Max reads 428.4 m against Balanesti Hill at 428 m. Moldova is the flattest country here, so the shading carries river terraces rather than relief.
use lib/gdal.nu
use lib/shading.nu

const EPSG      = "EPSG:3035"
const DATA_ROOT = "/mnt/osm/md"
const SRC       = "/mnt/osm/md/md_dtm.tif"

gdal require-proj $EPSG "shading-md.nu"

if not ($SRC | path exists) {
    error make {msg: $"($SRC) is missing — run /mnt/osm/gem15/queue-big.sh"}
}

shading run {
    code:      "md"
    src:       $SRC
    unscale:   false                             # Float32 metres, not scaled ints
    data_root: $DATA_ROOT
    tiles_dir: $"($DATA_ROOT)/tiles"
    out_tif:   $"($DATA_ROOT)/md-shading.tif"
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
