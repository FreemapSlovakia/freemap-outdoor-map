# 10 m contours for Montenegro, from the same GEM-15 surface as shading-me.nu.
#
# SOURCE IS THE SHADING PIPELINE'S OWN smooth2m TILES, not me_dtm.tif: those are
# already void-filled by its fill_md pass and cropped of their collars, so the
# contours and the hillshade describe one surface.
#
# NODATA IS nan, matching the band the tiles actually carry. The shading library
# deliberately does not stamp cfg.nodata on them, so the contour run has to take
# whatever is there or gdal_contour walks the sentinel as terrain.
use lib/gdal.nu
use lib/contours.nu

const DATA_DIR = "/mnt/osm/me"
const SRC_DIR  = "/mnt/osm/me/smooth2m"
const EPSG     = "EPSG:3035"

gdal require-proj $EPSG "contours-me.nu"

contours run {
    code:         "me"
    data_dir:     $DATA_DIR
    src_dir:      $SRC_DIR
    vrt:          $"($DATA_DIR)/me_dem_15m.vrt"
    dem_tif:      $"($DATA_DIR)/me_dem_15m.tif"
    gpkg:         $"($DATA_DIR)/me_contours.gpkg"
    table:        "cont_me_dtm"              # layer name inside the GPKG
    height_col:   "height"
    nodata:       "nan"
    epsg:         $EPSG
    interval:     10
    off_interval: 10                         # one pass
    parallel_off: 1
    cachemax_mb:  4096
}
