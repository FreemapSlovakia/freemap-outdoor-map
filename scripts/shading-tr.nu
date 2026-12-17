# Turkey, shaded from GEM-15 15 m instead of the global GEDTM30 fallback.
#
# NO OPEN NATIONAL DTM. Harita Genel Müdürlüğü publishes SAM12 (12 m DTM) and
# SYM5-L0 (5 m DSM) free of charge, but only to Turkish public institutions,
# municipalities and universities — SAM12's product page is titled "Yalnızca
# Kamu Kurumları İçin". The one openly published national model, TSYM3, is
# 3 arc-seconds of SRTM void-filled from 1:25 000 sheets, far below GEM-15.
#
# SOURCE IS /mnt/osm/tr/tr_dtm.tif — GEM-15 v1.1.0 DTM clipped to the country
# plus 10 km, voids filled from Copernicus GLO-30.
#
# close-river-voids.sh THEN remask-voids.sh, which is what makes the source
# usable: 64.513% of the cutline is valid, against 63.416% from the GLO-30 fill
# alone. The remask keeps a pixel only where the donor has a value or the source
# already had one. The donor arm keeps gdal_fillnodata's -md from smearing 1.5 km
# of coastal land height into the sea; the source arm keeps Ararat, whose
# Copernicus tiles are withheld along the Armenia and Azerbaijan border, so the
# donor alone deleted Turkey's highest peak.
#
# LAEA CENTRED ON TURKEY, NOT EPSG:3035 LIKE THE REST OF THIS SERIES. Turkey is
# 2000-3100 km from the 52N 10E origin of LAEA Europe, where the equal-area
# pixel is far from square: sampling 40k random points in the country polygon
# gives a median anisotropy of 3.56% and a maximum of 6.42% in Hakkari, which
# reads a 30 deg slope as 31.57 deg — 4.4 of one 8-bit shading step, above the
# whole-country maximum of every other member of the series. Re-centring the
# same projection on 39N 35E gives median 0.00% and maximum 0.40%. Turkey's own
# EPSG:5636 is LAEA Europe with the identical parameters, so it does not help.
#
# NO SMOOTHING, UNLIKE EVERY OTHER COUNTRY HERE — `smooth: null` skips the step.
# GEM-15 is already 1 m stereo predictions averaged to 15 m, so there is no
# survey noise to take out and the filter only removed real relief.
use lib/gdal.nu
use lib/shading.nu

const EPSG      = "+proj=laea +lat_0=39 +lon_0=35 +ellps=GRS80 +units=m +no_defs"
const DATA_ROOT = "/mnt/osm/tr"
const SRC       = "/mnt/osm/tr/tr_dtm.tif"

gdal require-proj $EPSG "shading-tr.nu"

if not ($SRC | path exists) {
    error make {msg: $"($SRC) is missing — run /mnt/osm/gem15/fill-tr.sh"}
}

shading run {
    code:      "tr"
    src:       $SRC
    unscale:   false                             # Float32 metres, not scaled ints
    data_root: $DATA_ROOT
    tiles_dir: $"($DATA_ROOT)/tiles"
    out_tif:   $"($DATA_ROOT)/tr-shading.tif"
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
    grid:      {kind: "pinned", x0: -900000, y0: -450000, id_width: 3}
}
