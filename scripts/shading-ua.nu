# Ukraine, shaded from GEM-15 15 m instead of the global GEDTM30 fallback.
#
# SOURCE IS /mnt/osm/ua/ua_dtm.tif — GEM-15 v1.1.0 DTM clipped to the country
# plus 10 km, voids filled from Copernicus GLO-30.
#
# LAEA CENTRED ON UKRAINE, NOT EPSG:3035 LIKE MOST OF THIS SERIES. Sampling 40k
# random points in the country polygon gives a median anisotropy of 1.58% and a
# maximum of 2.93% near 39.8E 47.9N under 3035, which reads a 30 deg slope as
# 30.72 deg — above the whole-country maximum of every other member of the
# series. Re-centring on 49N 31E gives median 0.07% and maximum 0.28%. Unlike
# Turkey, the re-centred grid is the larger one: 5.48 Gpx against 5.12, because
# Ukraine already sits almost due east of 3035's origin and so barely rotates.
#
# NO SMOOTHING, UNLIKE THE NATIONAL-LIDAR COUNTRIES — `smooth: null` skips the
# step. GEM-15 is already 1 m stereo predictions averaged to 15 m, so there is
# no survey noise to take out and the filter only removed real relief.
use lib/gdal.nu
use lib/shading.nu

const EPSG      = "+proj=laea +lat_0=49 +lon_0=31 +ellps=GRS80 +units=m +no_defs"
const DATA_ROOT = "/mnt/osm/ua"
const SRC       = "/mnt/osm/ua/ua_dtm.tif"

gdal require-proj $EPSG "shading-ua.nu"

if not ($SRC | path exists) {
    error make {msg: $"($SRC) is missing — run /mnt/osm/gem15/fill-ua.sh"}
}

shading run {
    code:      "ua"
    src:       $SRC
    unscale:   false                             # Float32 metres, not scaled ints
    data_root: $DATA_ROOT
    tiles_dir: $"($DATA_ROOT)/tiles"
    out_tif:   $"($DATA_ROOT)/ua-shading.tif"
    nodata:    "-9999"
    zoom:      13
    parallel:  12
    tmpdir:    "/dev/shm"
    step:      30000                             # m; 2000 px at 15 m
    collar:    150                               # 10 px of context for -compute_edges
    crop:      3
    clamp:     true                              # single raster, extent not step-aligned
    fill_md:   5                                 # px; the big voids are already closed
    dem_tr:    15                                # m; nothing to gain upsampling a 15 m source
    smooth:    null                              # see header: nothing to smooth
    prefilter: null
    # The origin is below the data extent and a whole number of steps from it.
    grid:      {kind: "pinned", x0: -720000, y0: -600000, id_width: 3}
}
