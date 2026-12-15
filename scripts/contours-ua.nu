# 10 m contours for Ukraine, from the same GEM-15 surface as shading-ua.nu.
#
# SOURCE IS THE SHADING PIPELINE'S OWN smooth2m TILES, not ua_dtm.tif: those are
# already void-filled by its fill_md pass and cropped of their collars, so the
# contours and the hillshade describe one surface.
#
# NODATA IS nan, matching the band the tiles actually carry. The shading library
# deliberately does not stamp cfg.nodata on them, so the contour run has to take
# whatever is there or gdal_contour walks the sentinel as terrain.
#
# THE TWO CRS SPELLINGS ARE BOTH NEEDED. require-proj resolves the proj string,
# which is what the tiles carry; `epsg` only feeds the splitter hint, and
# splitter-rs reprojects with PostGIS ST_Transform, which takes an SRID integer.
# 990049 is this grid registered in the local spatial_ref_sys — it is resolved
# by PostGIS, not by PROJ, so EPSG:990049 would fail require-proj.
use lib/gdal.nu
use lib/contours.nu

const DATA_DIR = "/mnt/osm/ua"
const SRC_DIR  = "/mnt/osm/ua/smooth2m"
const PROJ     = "+proj=laea +lat_0=49 +lon_0=31 +ellps=GRS80 +units=m +no_defs"

gdal require-proj $PROJ "contours-ua.nu"

contours run {
    code:         "ua"
    data_dir:     $DATA_DIR
    src_dir:      $SRC_DIR
    vrt:          $"($DATA_DIR)/ua_dem_15m.vrt"
    dem_tif:      $"($DATA_DIR)/ua_dem_15m.tif"
    gpkg:         $"($DATA_DIR)/ua_contours.gpkg"
    table:        "cont_ua_dtm"
    height_col:   "height"
    nodata:       "nan"
    epsg:         "EPSG:990049"
    interval:     10
    # Five offset passes. gdal_contour holds every unclosed line, about 55 MB a
    # level measured on Turkey, and Ukraine spans -392 m (the Kryvyi Rih iron-ore
    # pits) to 2057 m — so one pass would carry ~245 levels and 13 GB.
    off_interval: 50
    parallel_off: 2
    cachemax_mb:  2048
}
