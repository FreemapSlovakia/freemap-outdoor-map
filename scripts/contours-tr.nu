# 10 m contours for Turkey, from the same GEM-15 surface as shading-tr.nu.
#
# SOURCE IS THE SHADING PIPELINE'S OWN smooth2m TILES, not tr_dtm.tif: those are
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
# 990039 is this grid registered in the local spatial_ref_sys — it is resolved
# by PostGIS, not by PROJ, so EPSG:990039 would fail require-proj.
use lib/gdal.nu
use lib/contours.nu

const DATA_DIR = "/mnt/osm/tr"
const SRC_DIR  = "/mnt/osm/tr/smooth2m"
const PROJ     = "+proj=laea +lat_0=39 +lon_0=35 +ellps=GRS80 +units=m +no_defs"

gdal require-proj $PROJ "contours-tr.nu"

contours run {
    code:         "tr"
    data_dir:     $DATA_DIR
    src_dir:      $SRC_DIR
    vrt:          $"($DATA_DIR)/tr_dem_15m.vrt"
    dem_tif:      $"($DATA_DIR)/tr_dem_15m.tif"
    gpkg:         $"($DATA_DIR)/tr_contours.gpkg"
    table:        "cont_tr_dtm"
    height_col:   "height"
    nodata:       "nan"
    epsg:         "EPSG:990039"
    interval:     10
    # Ten offset passes, like Bayern. Turkey spans 0-5119 m, so one pass carries
    # ~512 levels and gdal_contour held 28.4 GB of unclosed lines before the OOM
    # killer got near it — about 55 MB a level, so ~51 levels a pass is ~2.8 GB.
    off_interval: 100
    parallel_off: 2
    cachemax_mb:  2048
}
