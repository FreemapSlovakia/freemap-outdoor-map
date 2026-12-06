# Western Romania, shaded from 10 m lidar instead of the 15 m GEM-15 that covers
# the rest of the country.
#
# COVERS 11% OF ROMANIA, 26,394 km2 of the Cris, Mures, Timis and Bega basins.
# `sonny_ro` sits above `ro` in MAPRENDER_HILLSHADING_HIERARCHY, so GEM-15 keeps
# the rest of the country and shows through this one's holes.
#
# SOURCE IS A DERIVED PRODUCT, not the LAKI II survey: the raw tiles are gone
# everywhere, confirmed with the processor who made this from them. It is lidar
# only, with none of the SRTM fill his merged models carry.
#
# EPSG:3844 IS LOAD-BEARING AND THE FILE DOES NOT SAY SO. Its GeoTIFF keys claim
# a custom EPSG:4284 that GDAL warns about, and reading them as written misplaces
# the grid by ~20 m: measured against GEM-15, the keys give 23.10 m std where
# EPSG:3844 gives 2.10 m. sonny_ro_dtm.tif has the override baked in.
# AREA_OR_POINT=Point in the original is spurious — applying the half-pixel shift
# makes alignment worse (MAD 0.85 m against 0.55 m), so the geotransform is
# already area-convention.
#
# NO SMOOTHING. --filter 11 spans 110 m of ground at 10 m, and resampling ~1 m
# lidar to 10 m has already averaged ~100 returns a cell, so there is no survey
# noise left to take out.
#
# fill_md IS 0, UNLIKE EVERY OTHER COUNTRY HERE. The 23 interior holes — one
# 75.9 km2 survey gap in the Apuseni, five missing 2 km tiles, 17 specks — are
# left as nodata so the hierarchy falls through to GEM-15 rather than this run
# inventing terrain for them.
#
# HEIGHTS ARE QUANTISED TO 0.1 m: 85.6% of pixels sit exactly on a decimetre
# lattice. That is a 0.57 deg slope quantum, visible as faint mottling at native
# resolution; the warp to the z14 pixel averages it away.
use lib/gdal.nu
use lib/shading.nu

const EPSG      = "EPSG:3844"
const DATA_ROOT = "/mnt/osm/sonny_ro"
const SRC       = "/mnt/osm/sonny_ro/sonny_ro_dtm.tif"

gdal require-proj $EPSG "shading-sonny_ro.nu"

if not ($SRC | path exists) {
    error make {msg: $"($SRC) is missing — build it from the delivered GeoTIFF first"}
}

shading run {
    code:      "sonny_ro"
    src:       $SRC
    unscale:   false                             # Float32 metres, not scaled ints
    data_root: $DATA_ROOT
    tiles_dir: $"($DATA_ROOT)/tiles"
    out_tif:   $"($DATA_ROOT)/sonny_ro-shading.tif"
    nodata:    "-9999"
    zoom:      14                                # 9.554 m, matching the 10 m source
    parallel:  12
    tmpdir:    "/dev/shm"
    step:      20000                             # m; 2000 px at 10 m
    collar:    100                               # 10 px of context for -compute_edges
    crop:      3
    clamp:     true                              # single raster, extent not step-aligned
    fill_md:   0                                 # see header: holes stay nodata
    dem_tr:    10                                # m; the source's own resolution
    smooth:    null                              # see header: nothing to smooth
    prefilter: null
    grid:      {kind: "pinned", x0: 0, y0: 0, id_width: 3}
}
