# 10 m contours for Bosnia and Herzegovina, from the same GEM-15 surface as shading-ba.nu.
#
# SOURCE IS THE SHADING PIPELINE'S OWN smooth2m TILES, not ba_dtm.tif: those are
# already void-filled by its fill_md pass and cropped of their collars, so the
# contours and the hillshade describe one surface. Reading the DTM directly
# would reintroduce the crumbs GLO-30 and fill_md took out.
#
# NODATA IS nan, matching the band the tiles actually carry. The shading library
# deliberately does not stamp cfg.nodata on them, so the contour run has to take
# whatever is there or gdal_contour walks the sentinel as terrain.
#
# THE TILES CARRY NO SMOOTHING — shading-ba.nu runs `smooth: null` — so these
# follow the 15 m source directly. Ground runs to Maglic, 2386 m.
use lib/gdal.nu
use lib/contours.nu

const DATA_DIR = "/mnt/osm/ba"
const SRC_DIR  = "/mnt/osm/ba/smooth2m"
const EPSG     = "EPSG:3035"

gdal require-proj $EPSG "contours-ba.nu"

contours run {
    code:         "ba"
    data_dir:     $DATA_DIR
    src_dir:      $SRC_DIR
    vrt:          $"($DATA_DIR)/ba_dem_15m.vrt"
    dem_tif:      $"($DATA_DIR)/ba_dem_15m.tif"
    gpkg:         $"($DATA_DIR)/ba_contours.gpkg"
    table:        "cont_ba_dtm"              # layer name inside the GPKG
    height_col:   "height"
    nodata:       "nan"
    epsg:         $EPSG
    interval:     10
    off_interval: 10                         # one pass
    parallel_off: 1
    cachemax_mb:  4096
}
