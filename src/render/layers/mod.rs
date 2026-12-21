pub use crate::render::categories::Category;
pub use ferries::{MIN_ZOOM as FERRY_MIN_ZOOM, NAMES_MIN_ZOOM as FERRY_NAMES_MIN_ZOOM};
pub use hillshading_datasets::HillshadingDatasets;
pub use hillshading_datasets::load_hillshading_datasets;
pub use landcover::{
    GOLF_PARTS, OVERLAY_TYPES as LANDCOVER_OVERLAY_TYPES, PAINT_DEFS, PAINTS as LANDCOVER_PAINTS,
    TYPE_SQL as LANDCOVER_TYPE_SQL, golf_parts_sql,
};
pub use national_park_names::label_flo as national_park_label_flo;
pub use pipeline::RenderError;
pub use pipeline::Shading;
pub use pipeline::key_enabled;
pub use pipeline::render;
pub use pois::{
    Def, INACCESSIBLE_ZOOM_DELAY, POI_ORDER, POIS, SHOP_TYPES, SUMMIT_CROSS_MIN_ZOOM,
    WAYMARKING_LEGEND_TYPES,
};
pub use pois::{Look, SpringLook, drinkable_marks, look as poi_look};
pub use routes::COLORS as ROUTE_COLORS;

mod aerialway_names;
mod background;
mod blur_edges;
mod bordered_area_names;
mod borders;
mod bridge_areas;
mod building_names;
pub mod buildings;
mod contours;
mod country_names;
mod custom;
mod decorations;
mod dry_land;
mod embankments;
mod feature_lines;
mod ferries;
mod fixmes;
mod geonames;
mod golf_hole_refs;
mod highway_names;
mod hillshading;
mod hillshading_datasets;
mod hillshading_footprint;
mod housenumbers;
mod landcover;
mod landcover_names;
pub mod legend_panel;
mod locality_names;
mod military_areas;
mod national_park_names;
mod pier_areas;
mod pipeline;
pub mod place_names;
mod pois;
mod power_towers_poles;
mod protected_areas;
pub mod road_access_restrictions;
pub mod roads;
mod routes;
mod sea;
mod shading_and_contours;
mod solar_power_plants;
mod special_park_names;
mod special_parks;
mod trees;
mod valleys_ridges;
mod water_area_names;
mod water_areas;
mod water_line_names;
mod water_lines;
