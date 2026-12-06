# 10 m contours for western Romania, from the same lidar surface as
# shading-sonny_ro.nu.
#
# SOURCE IS THE SHADING PIPELINE'S OWN smooth2m TILES, not sonny_ro_dtm.tif:
# those are cropped of their collars, so the contours and the hillshade describe
# one surface.
#
# THE HOLES CARRY THROUGH. shading-sonny_ro.nu runs with fill_md 0, so the
# Apuseni gap and the five missing tiles are nodata here too and no contour is
# drawn across them; `ro` supplies contours there.
#
# NODATA IS nan, matching the band the tiles actually carry. The shading library
# deliberately does not stamp cfg.nodata on them, so the contour run has to take
# whatever is there or gdal_contour walks the sentinel as terrain.
use lib/gdal.nu
use lib/contours.nu

const DATA_DIR = "/mnt/osm/sonny_ro"
const SRC_DIR  = "/mnt/osm/sonny_ro/smooth2m"
const EPSG     = "EPSG:3844"

gdal require-proj $EPSG "contours-sonny_ro.nu"

contours run {
    code:         "sonny_ro"
    data_dir:     $DATA_DIR
    src_dir:      $SRC_DIR
    vrt:          $"($DATA_DIR)/sonny_ro_dem_10m.vrt"
    dem_tif:      $"($DATA_DIR)/sonny_ro_dem_10m.tif"
    gpkg:         $"($DATA_DIR)/sonny_ro_contours.gpkg"
    table:        "cont_sonny_ro_dtm"
    height_col:   "height"
    nodata:       "nan"
    epsg:         $EPSG
    interval:     10
    off_interval: 10                         # one pass
    parallel_off: 1
    cachemax_mb:  4096
}
