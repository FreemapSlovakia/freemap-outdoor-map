# 10 m contours for Serbia, from the same GEM-15 surface as shading-rs.nu.
#
# SOURCE IS THE SHADING PIPELINE'S OWN smooth2m TILES, not rs_dtm.tif: those are
# already void-filled by its fill_md pass and cropped of their collars, so the
# contours and the hillshade describe one surface. Reading the DTM directly
# would reintroduce the crumbs GLO-30 and fill_md took out.
#
# NODATA IS nan, matching the band the tiles actually carry. The shading library
# deliberately does not stamp cfg.nodata on them, so the contour run has to take
# whatever is there or gdal_contour walks the sentinel as terrain.
#
# THE TILES CARRY NO SMOOTHING — shading-rs.nu runs `smooth: null` — so these
# follow the 15 m source directly. Ground runs to Midzor, 2169 m.
use lib/gdal.nu
use lib/contours.nu

const DATA_DIR = "/mnt/osm/rs"
const SRC_DIR  = "/mnt/osm/rs/smooth2m"
const EPSG     = "EPSG:3035"

gdal require-proj $EPSG "contours-rs.nu"

contours run {
    code:         "rs"
    data_dir:     $DATA_DIR
    src_dir:      $SRC_DIR
    vrt:          $"($DATA_DIR)/rs_dem_15m.vrt"
    dem_tif:      $"($DATA_DIR)/rs_dem_15m.tif"
    gpkg:         $"($DATA_DIR)/rs_contours.gpkg"
    table:        "cont_rs_dtm"              # layer name inside the GPKG
    height_col:   "height"
    nodata:       "nan"
    epsg:         $EPSG
    interval:     10
    off_interval: 10                         # one pass
    parallel_off: 1
    cachemax_mb:  4096
}
