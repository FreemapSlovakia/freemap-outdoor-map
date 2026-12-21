use crate::render::{colors::Color, image_format::ImageFormat, legend::LegendItemData};
use clap::ValueEnum;
use colorsys::RgbRatio;
use cosmic_text::Weight;
use enumset::EnumSetType;
use geo::Geometry;
use geo::Rect;
use geojson::Feature;
use serde::Deserialize;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

#[derive(Debug, Hash, ValueEnum, EnumSetType)]
pub enum RenderLayer {
    Shading,
    Contours,
    Sea,
    Geonames,
    CountryNames,
    CountryBorders,
    RoutesHiking,
    RoutesHikingKst,
    RoutesHorse,
    RoutesBicycle,
    RoutesSki,
    SacScale,
    Smoothness,
    MtbScale,
    PisteDifficulty,
    ViaFerrataScale,
    Waymarking,
    Landcover,
    WaterAreas,
    Buildings,
    PierAreas,
    BridgeAreas,
    SolarPlants,
    Trees,
    Cutlines,
}

#[derive(Deserialize, Debug, Clone, Copy)]
#[serde(rename_all = "kebab-case")]
pub enum CustomLayerOrder {
    Natural,
    Topmost,
}

/// Glow halo drawn behind the custom features.
#[derive(Debug, Clone)]
pub struct Glow {
    /// Halo color; its alpha is the opacity at which the whole glow layer is
    /// composited.
    pub color: RgbRatio,
    /// Width (in tile/CSS pixels) the halo extends on each side of a line /
    /// polygon edge or marker outline.
    pub width: f64,
}

/// Optional styling overrides for the custom layer's text labels (the feature
/// `title`s). Each `None` keeps the built-in default, which differs per label
/// kind (point labels are blue and bold, line/polygon labels follow the text
/// defaults), so the overrides are applied field-by-field rather than as a
/// whole style.
#[derive(Debug, Clone, Copy, Default)]
pub struct LabelStyle {
    /// Text fill color. `None` keeps the per-kind default.
    pub color: Option<Color>,
    /// Font weight. `None` keeps the per-kind default.
    pub weight: Option<Weight>,
    /// Font size in tile/CSS pixels. `None` keeps the default (`15.0`).
    pub size: Option<f64>,
}

#[derive(Debug, Clone)]
pub struct CustomLayer {
    pub features: Vec<Feature>,
    pub order: CustomLayerOrder,
    /// Optional glow halo. `None` disables the glow entirely.
    pub glow_color: Option<Glow>,
    /// Styling overrides for feature `title` labels.
    pub label_style: LabelStyle,
}

/// Cartographic decorations drawn on top of the finished map (scale bar, north
/// arrow, attribution, logo), and the legend beside it. All opt-in (a `None`/`false`
/// field is omitted). The
/// north-arrow label is provided by the client for localization — "N" in
/// English but "S" (sever) in Slovak; the scale bar uses the universal SI unit
/// symbols (m/km) directly. `center_lat` is the bbox center latitude in degrees
/// (WGS84), used to correct the Web-Mercator scale for the scale bar.
#[derive(Debug, Clone)]
pub struct Decorations {
    pub scale_bar: bool,
    pub north_arrow: Option<String>,
    pub attribution: Option<AttributionDecoration>,
    pub legend: Option<LegendDecoration>,
    pub logo: Option<Logo>,
    pub center_lat: f64,
}

/// The portal logo drawn in the top-left corner: the map is served under both
/// domains, so the client names the one it was exported from.
#[derive(Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Logo {
    Sk,
    Eu,
}

/// A panel beside the map listing the legend items it draws. Every word on it is
/// the caller's, so it is drawn in the reader's language: an item without a label
/// is left out.
#[derive(Debug, Clone)]
pub struct LegendDecoration {
    pub title: Option<String>,
    /// Section headings by category key (`roads-and-paths`, …).
    pub categories: HashMap<String, String>,
    /// Item labels by legend item id.
    pub items: HashMap<String, String>,
}

/// What to draw the attribution line from. The datasets are not in here: only
/// the finished render knows which of them contributed a pixel, so the text is
/// composed at drawing time from the render's own codes.
#[derive(Debug, Clone)]
pub struct AttributionDecoration {
    /// Credits the renderer cannot know — whatever the exported features earn.
    /// Drawn after this map's own credit, in the order given.
    pub extra: Vec<String>,
    /// Dataset code to the titles crediting it, for every code there is.
    pub catalog: Arc<BTreeMap<String, Vec<String>>>,
    /// Titles the caller words itself, by code. Only `map` — this renderer's
    /// own credit — and OpenStreetMap's are honoured, because the catalog holds
    /// those in English alone. Every other title is a rights-holder's own
    /// string in every language, and one code can carry several of them, which
    /// a single replacement could not stand in for.
    pub overrides: HashMap<String, String>,
    /// Titles of the datasets the raster background drew from, resolved through
    /// its own server's licences.
    pub background: Vec<String>,
}

impl RenderLayer {
    /// Whether the map draws this of its own accord. A base layer is part of the
    /// map and goes only when a request takes it away; an extra is never drawn
    /// unless a request asks for it.
    ///
    /// The split is what lets [`Layers`] keep two lists that each mean one thing.
    pub const fn is_base(self) -> bool {
        matches!(
            self,
            Self::Sea
                | Self::Landcover
                | Self::WaterAreas
                | Self::Buildings
                | Self::PierAreas
                | Self::BridgeAreas
                | Self::SolarPlants
                | Self::Trees
                | Self::Cutlines
        )
    }
}

/// Which layers a request draws.
///
/// `add` names layers to draw and `omit` names base layers to drop, which
/// [`Layers::validate`] enforces. An overlay is `base_map: false` plus the
/// layers it wants, base ones included; an overlay for something that draws its
/// own ground, an aerial image above all, is `base_map: true` with the ground
/// omitted.
///
/// Anything but `base_map: true` with an empty `omit` leaves part of the surface
/// unpainted, so it needs an alpha-capable format to be of any use.
#[derive(Debug, Clone)]
pub struct Layers {
    /// Whether the layers the map draws by itself are drawn at all.
    pub base_map: bool,
    /// Layers to draw. A base one only without `base_map`, which draws it already.
    pub add: HashSet<RenderLayer>,
    /// Base layers to drop. Only [`RenderLayer`]s that are `is_base`.
    pub omit: HashSet<RenderLayer>,
}

impl Layers {
    /// The whole map, plus `add`.
    pub fn map(add: HashSet<RenderLayer>) -> Self {
        Self {
            base_map: true,
            add,
            omit: HashSet::new(),
        }
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.base_map
            && let Some(layer) = self.add.iter().find(|layer| layer.is_base())
        {
            return Err(format!(
                "{layer:?} is part of the map, so it belongs in the omit list, not the render list"
            ));
        }

        if let Some(layer) = self.omit.iter().find(|layer| !layer.is_base()) {
            return Err(format!(
                "{layer:?} is not part of the map, so omitting it does nothing - leave it out of the render list instead"
            ));
        }

        Ok(())
    }

    /// Whether `layer` is drawn.
    pub fn draws(&self, layer: RenderLayer) -> bool {
        if layer.is_base() && self.base_map {
            !self.omit.contains(&layer)
        } else {
            self.add.contains(&layer)
        }
    }

    /// Whether the map's own layers are drawn untouched — the only case that
    /// paints the whole surface.
    pub fn is_whole_map(&self) -> bool {
        self.base_map && self.omit.is_empty()
    }
}

/// A raster mosaic drawn beneath everything else, fetched before the render.
#[derive(Clone)]
pub struct Background {
    /// Cairo `ARgb32`: premultiplied BGRA, `stride` bytes a row.
    pub data: Arc<Vec<u8>>,
    pub width: i32,
    pub height: i32,
    pub stride: i32,
    /// The mosaic's top-left corner in the map's logical pixels.
    pub origin: (f64, f64),
    /// Logical pixels per mosaic pixel.
    pub pixel_size: f64,
}

impl std::fmt::Debug for Background {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Background")
            .field("width", &self.width)
            .field("height", &self.height)
            .field("origin", &self.origin)
            .field("pixel_size", &self.pixel_size)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone)]
pub struct RenderRequest {
    pub bbox: Rect<f64>,
    pub zoom: u8,
    pub scale: f64,
    pub format: ImageFormat,
    pub layers: Layers,
    pub coverage_geometry: Option<Arc<Geometry>>,
    pub custom_layer: Option<CustomLayer>,
    pub legend: Option<LegendItemData>,
    pub decorations: Option<Decorations>,
    /// Write `96 × scale` DPI into a raster image, for a file that gets printed.
    pub print_density: bool,
    pub background: Option<Background>,
}

impl RenderRequest {
    pub const fn new(
        bbox: Rect<f64>,
        zoom: u8,
        scale: f64,
        format: ImageFormat,
        layers: Layers,
        coverage_geometry: Option<Arc<Geometry>>,
    ) -> Self {
        Self {
            bbox,
            zoom,
            scale,
            format,
            layers,
            coverage_geometry,
            custom_layer: None,
            legend: None,
            decorations: None,
            print_density: false,
            background: None,
        }
    }
}
