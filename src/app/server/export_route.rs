use crate::{
    app::server::{
        app_state::AppState,
        export_background::{self, ExportBackground},
        routes::ServerOptions,
    },
    render::{
        ATTRIBUTION_HEADER, Attribution, AttributionDecoration, CustomLayer, CustomLayerOrder,
        Decorations, Glow, ImageFormat, LabelStyle, Layers, LegendDecoration, Logo, RenderLayer,
        RenderRequest, RenderWorkerPool, bbox_size_in_pixels,
    },
};
use axum::{
    body::Body,
    extract::{Json, Query, State},
    http::{HeaderMap, Response, StatusCode, header::AUTHORIZATION},
};
use clap::ValueEnum as _;
use colorsys::{Rgb, RgbRatio};
use cosmic_text::Weight;
use geo::Rect;
use geojson::{Feature, GeoJson};
use rand::TryRng;
use serde::Deserialize;
use serde_json::json;
use std::{
    collections::{HashMap, HashSet},
    fmt::Write as _,
    io::ErrorKind,
    path::{Path, PathBuf},
    sync::{
        Arc, LazyLock,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};
use tokio::{
    fs,
    sync::{Mutex, Notify, Semaphore, watch},
    time::sleep,
};
use tokio_util::io::ReaderStream;

pub struct ExportState {
    jobs: Mutex<HashMap<String, Arc<ExportJob>>>,
    semaphore: Arc<Semaphore>,
    max_pixels: u64,
    abandon_grace: Duration,
    retention: Duration,
    background_hosts: Vec<String>,
    http: reqwest::Client,
    auth_url: Option<String>,
    premium_from_zoom: u8,
}

impl ExportState {
    pub(crate) fn new(options: &ServerOptions) -> Self {
        Self {
            jobs: Mutex::default(),
            semaphore: Arc::new(Semaphore::new(options.max_parallel_exports.max(1))),
            max_pixels: options.max_export_pixels,
            abandon_grace: options.export_abandon_grace,
            retention: options.export_retention,
            background_hosts: options.export_background_hosts.clone(),
            http: export_background::http_client(),
            auth_url: options.export_auth_url.clone(),
            premium_from_zoom: options.export_premium_from_zoom,
        }
    }
}

/// Response header carrying the background tiles' codes, comma-separated as
/// their own server spells them; present only for an export with a background.
const BACKGROUND_ATTRIBUTION_HEADER: &str = "X-Background-Attribution";

/// What a finished export credits.
#[derive(Clone, Debug)]
struct ExportCredits {
    attribution: Attribution,
    background: Option<String>,
}

impl ExportCredits {
    fn headers(&self, mut builder: axum::http::response::Builder) -> axum::http::response::Builder {
        builder = builder.header(ATTRIBUTION_HEADER, self.attribution.encode());

        if let Some(codes) = &self.background {
            builder = builder.header(BACKGROUND_ATTRIBUTION_HEADER, codes);
        }

        builder
    }
}

/// Where the finished render lands and how it is served back.
struct ExportOutput {
    file_path: PathBuf,
    filename: String,
    content_type: &'static str,
}

struct ExportJob {
    token: String,
    output: ExportOutput,
    status: Mutex<ExportStatus>,
    notify: Notify,
    poller_count: AtomicUsize,
    poller_change: Notify,
    cancel: watch::Sender<bool>,
}

/// The temp file belongs to the job, so it goes when the last holder — a
/// streaming download, or the job's own task — lets go. No code path has to
/// remember to unlink it.
impl Drop for ExportJob {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.output.file_path);
    }
}

enum ExportStatus {
    Pending,
    Done(Result<ExportCredits, ExportError>),
}

#[derive(Clone, Debug)]
enum ExportError {
    Abandoned,
    Render,
    Background,
}

impl ExportError {
    const fn status_code(&self) -> StatusCode {
        match self {
            Self::Abandoned => StatusCode::GONE,
            Self::Render => StatusCode::INTERNAL_SERVER_ERROR,
            Self::Background => StatusCode::BAD_GATEWAY,
        }
    }
}

#[derive(Deserialize, Debug)]
pub struct ExportRequest {
    zoom: u8,
    bbox: [f64; 4],
    format: Option<String>,
    /// Quality for the lossy formats, `jpeg` and `webp-lossy`, 0..=100.
    /// Ignored by the others.
    quality: Option<f32>,
    scale: Option<f64>,
    features: Option<ExportFeatures>,
    decorations: Option<ExportDecorations>,
}

#[derive(Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ExportDecorations {
    scale_bar: Option<bool>,
    north_arrow: Option<String>,
    attribution: Option<ExportAttribution>,
    legend: Option<ExportLegend>,
    logo: Option<Logo>,
}

/// Asks for a legend panel beside the map. Only the render knows which items it
/// drew, so the client sends a label for every item it may need, and the panel
/// lists the drawn ones it has a label for.
#[derive(Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ExportLegend {
    title: Option<String>,
    /// Section headings by category key, as `/legend` names them.
    #[serde(default)]
    categories: HashMap<String, String>,
    /// Item labels by legend item id, as `/legend` names them.
    #[serde(default)]
    items: HashMap<String, String>,
}

impl ExportLegend {
    /// Room for the whole catalogue, which is what a client sends.
    fn within_limits(&self) -> bool {
        const MAX_ITEMS: usize = 4000;
        const MAX_CATEGORIES: usize = 64;
        const MAX_LEN: usize = 200;

        self.items.len() <= MAX_ITEMS
            && self.categories.len() <= MAX_CATEGORIES
            && self
                .title
                .as_ref()
                .is_none_or(|title| title.len() <= MAX_LEN)
            && self
                .items
                .iter()
                .chain(&self.categories)
                .all(|(key, label)| key.len() <= MAX_LEN && label.len() <= MAX_LEN)
    }
}

/// Asks for the attribution line. Its text is not the client's to send: only the
/// render knows which datasets it drew from, so the client contributes what the
/// renderer cannot know and the renderer appends the rest.
#[derive(Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ExportAttribution {
    /// Whatever the exported features earn — routers above all. Drawn after this
    /// map's own credit, in the order given.
    #[serde(default)]
    extra: Vec<String>,
    /// Titles the client words itself, by dataset code, replacing `/licenses`'.
    /// Only OpenStreetMap's is translated; the rest are the rights-holders' own
    /// strings, the same in every language.
    #[serde(default)]
    titles: HashMap<String, String>,
}

impl ExportAttribution {
    /// `/export` takes no credentials, and every credit sent is measured and
    /// drawn, so a caller cannot hand over an unbounded list of them.
    fn within_limits(&self) -> bool {
        const MAX_ENTRIES: usize = 32;
        const MAX_LEN: usize = 200;

        self.extra.len() <= MAX_ENTRIES
            && self.titles.len() <= MAX_ENTRIES
            && self.extra.iter().all(|credit| credit.len() <= MAX_LEN)
            && self.titles.values().all(|title| title.len() <= MAX_LEN)
    }
}

/// Every base layer but `Buildings` — derived from [`RenderLayer::is_base`] so a
/// new one cannot be added to the renderer and forgotten here.
static GROUND_COVER: LazyLock<Vec<RenderLayer>> = LazyLock::new(|| {
    RenderLayer::value_variants()
        .iter()
        .copied()
        .filter(|layer| layer.is_base() && *layer != RenderLayer::Buildings)
        .collect()
});

/// Client-toggleable map layers. Each maps to one [`RenderLayer`]; the set sent
/// in the request lists exactly which of these are enabled (membership = on).
#[derive(Deserialize, Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[serde(rename_all = "camelCase")]
pub enum ExportLayer {
    Shading,
    Contours,
    BicycleTrails,
    HorseTrails,
    HikingTrails,
    SkiTrails,
    SacScale,
    Smoothness,
    MtbScale,
    PisteDifficulty,
    ViaFerrataScale,
    Waymarking,
    /// Everything that covers the ground, as one switch: an aerial image shows
    /// all of it better than the map can, and until a client wants them apart
    /// there is no reason to make it name eight.
    GroundCover,
    Buildings,
}

impl ExportLayer {
    const ALL: [Self; 14] = [
        Self::Shading,
        Self::Contours,
        Self::BicycleTrails,
        Self::HorseTrails,
        Self::HikingTrails,
        Self::SkiTrails,
        Self::SacScale,
        Self::Smoothness,
        Self::MtbScale,
        Self::PisteDifficulty,
        Self::ViaFerrataScale,
        Self::Waymarking,
        Self::GroundCover,
        Self::Buildings,
    ];

    fn render_layers(self) -> &'static [RenderLayer] {
        match self {
            Self::Shading => &[RenderLayer::Shading],
            Self::Contours => &[RenderLayer::Contours],
            Self::BicycleTrails => &[RenderLayer::RoutesBicycle],
            Self::HorseTrails => &[RenderLayer::RoutesHorse],
            Self::HikingTrails => &[RenderLayer::RoutesHiking],
            Self::SkiTrails => &[RenderLayer::RoutesSki],
            Self::SacScale => &[RenderLayer::SacScale],
            Self::Smoothness => &[RenderLayer::Smoothness],
            Self::MtbScale => &[RenderLayer::MtbScale],
            Self::PisteDifficulty => &[RenderLayer::PisteDifficulty],
            Self::ViaFerrataScale => &[RenderLayer::ViaFerrataScale],
            Self::Waymarking => &[RenderLayer::Waymarking],
            Self::Buildings => &[RenderLayer::Buildings],
            // Every base layer but `Buildings`, which stays its own switch.
            Self::GroundCover => &GROUND_COVER,
        }
    }
}

// A client sending a field this no longer has - `layerMode`, say - should hear
// about it rather than quietly get the whole map.
#[derive(Deserialize, Debug)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ExportFeatures {
    /// Toggleable layers that are enabled. Absent keeps the server defaults; a
    /// present set explicitly turns each toggleable layer on (in set) or off.
    /// `groundCover` and `buildings` only without `baseMap`, which draws them.
    layers: Option<HashSet<ExportLayer>>,
    /// Whether to draw the layers the map draws by itself. False makes the
    /// export an overlay of nothing but `layers`. Defaults to true.
    base_map: Option<bool>,
    /// Base-map layers to drop — for an overlay over something that draws its
    /// own ground, an aerial image above all. `layers` adds, this takes away.
    #[serde(default)]
    omit: HashSet<ExportLayer>,
    /// Custom `GeoJSON` overlay layer and its rendering options. Absent means no
    /// overlay.
    custom_layer: Option<ExportCustomLayer>,
    /// An XYZ raster beneath everything the renderer draws.
    background: Option<ExportBackground>,
}

/// A custom `GeoJSON` overlay plus its rendering options. The options
/// (`feature_collection_order`, `glow_color`, `glow_width`, `label_color`,
/// `label_weight`, `label_size`) only make sense when there are features to
/// draw, so they live here alongside the (mandatory) `feature_collection`
/// rather than on [`ExportFeatures`]. Marker size is baked into each feature's
/// `marker-svg` (drawn at its natural size), so there is no marker-width field.
#[derive(Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ExportCustomLayer {
    /// `GeoJSON` `FeatureCollection` to render as the overlay.
    feature_collection: serde_json::Value,
    /// Where in the layer stack to draw the overlay. Defaults to
    /// [`CustomLayerOrder::Topmost`].
    feature_collection_order: Option<CustomLayerOrder>,
    /// Glow halo color for the custom features, as a CSS color string. The alpha
    /// channel is the glow opacity (e.g. `#00000040` or `rgba(0,0,0,0.25)`).
    /// Omitted/empty disables the glow.
    glow_color: Option<String>,
    /// Width (in tile/CSS pixels) the glow halo extends on each side. Defaults to
    /// [`DEFAULT_GLOW_WIDTH`]. Only used when `glow_color` is set.
    glow_width: Option<f64>,
    /// Text color for feature `title` labels, as a CSS color string (e.g.
    /// `#0000ff` or `rgb(0,0,255)`). Omitted/empty keeps the per-kind default
    /// (blue for point labels, black for line/polygon labels).
    label_color: Option<String>,
    /// Font weight for feature `title` labels (e.g. `400` normal, `700` bold).
    /// Omitted keeps the per-kind default (bold for point labels, normal for
    /// line/polygon labels).
    label_weight: Option<u16>,
    /// Font size (in tile/CSS pixels) for feature `title` labels. Omitted keeps
    /// the default ([`DEFAULT_LABEL_SIZE`]).
    label_size: Option<f64>,
}

/// The longest side libwebp encodes.
const WEBP_MAX_SIDE: u32 = 16383;

/// Default per-side glow halo width.
const DEFAULT_GLOW_WIDTH: f64 = 2.0;

/// Default font size (tile/CSS px) for custom-feature labels, matching the
/// in-app overlay label size.
const DEFAULT_LABEL_SIZE: f64 = 15.0;

#[derive(Deserialize)]
pub struct TokenQuery {
    token: String,
}

pub async fn post(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(mut request): Json<ExportRequest>,
) -> Response<Body> {
    let (format, ext, content_type) = match parse_format(request.format.as_deref(), request.quality)
    {
        Ok(value) => value,
        Err(response) => return *response,
    };

    let authorization = headers
        .get(AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned);

    if let Some(auth_url) = &state.export_state.auth_url
        && request.zoom >= state.export_state.premium_from_zoom
        && !is_premium(&state.export_state.http, auth_url, authorization.as_deref()).await
    {
        return Response::builder()
            .status(StatusCode::FORBIDDEN)
            .header("Content-Type", "application/json")
            .body(Body::from(
                json!({ "error": "premium_required" }).to_string(),
            ))
            .expect("premium required body");
    }

    let mut background = request
        .features
        .as_mut()
        .and_then(|features| features.background.take());

    if let Some(background) = &mut background {
        background.authorization.clone_from(&authorization);
    }

    if background
        .as_ref()
        .is_some_and(|background| !background.is_allowed(&state.export_state.background_hosts))
    {
        return bad_request();
    }

    let scale = request.scale.unwrap_or(1.0);

    if !(scale.is_finite() && scale > 0.0) {
        return bad_request();
    }

    let bbox = bbox4326_to_3857(request.bbox);

    let rect = Rect::new((bbox[0], bbox[1]), (bbox[2], bbox[3]));

    let max_pixels = state.export_state.max_pixels;

    let wants_legend = request
        .decorations
        .as_ref()
        .is_some_and(|decorations| decorations.legend.is_some());

    // The legend panel is never wider than the map.
    let width_factor: u32 = if wants_legend { 2 } else { 1 };

    let size = bbox_size_in_pixels(rect, request.zoom as f64);

    let estimated = u64::from(size.width) * u64::from(size.height) * u64::from(width_factor);

    // libwebp caps a side, so for WebP the cap on pixels is lower where a side
    // reaches it; the area at this aspect ratio keeps the client's zoom search valid.
    let max_pixels = if matches!(format, ImageFormat::Webp(_)) {
        let longest =
            (f64::from(size.width) * f64::from(width_factor)).max(f64::from(size.height)) * scale;

        let shrink = (f64::from(WEBP_MAX_SIDE) / longest).min(1.0);

        max_pixels.min((estimated as f64 * shrink * shrink) as u64)
    } else {
        max_pixels
    };

    if estimated > max_pixels {
        return Response::builder()
            .status(StatusCode::PAYLOAD_TOO_LARGE)
            .header("Content-Type", "application/json")
            .body(Body::from(
                json!({
                    "error": "export_too_large",
                    "estimatedPixels": estimated,
                    "maxPixels": max_pixels,
                })
                .to_string(),
            ))
            .expect("too large body");
    }

    let token = generate_token();

    let filename = format!("export-{token}.{ext}");

    let file_path = std::env::temp_dir().join(&filename);

    let base_map = request
        .features
        .as_ref()
        .and_then(|features| features.base_map)
        .unwrap_or(true);

    // An overlay names the extras it wants outright; the server defaults
    // describe the map, and would arrive uninvited.
    let mut render = if base_map {
        state.default_render.clone()
    } else {
        HashSet::new()
    };

    if let Some(features) = &request.features
        && let Some(layers) = &features.layers
    {
        // A base layer named beside the base map is refused by `validate`.
        for export_layer in ExportLayer::ALL {
            let on = layers.contains(&export_layer);

            for render_layer in export_layer.render_layers() {
                if on {
                    render.insert(*render_layer);
                } else {
                    render.remove(render_layer);
                }
            }
        }
    }

    let layers = Layers {
        base_map,
        add: render,
        omit: request
            .features
            .as_ref()
            .map_or_else(HashSet::new, |features| {
                features
                    .omit
                    .iter()
                    .flat_map(|layer| layer.render_layers())
                    .copied()
                    .collect()
            }),
    };

    if layers.validate().is_err() {
        return bad_request();
    }

    // Same reason as the variant check: an overlay in an opaque format comes out
    // on solid black, which is not what anyone asking for one wants. Over a
    // background it comes out on that background, on white where it has gaps.
    if !layers.is_whole_map() && !format.has_alpha() && background.is_none() {
        return bad_request();
    }

    let mut render_request = RenderRequest::new(rect, request.zoom, scale, format, layers, None);

    render_request.print_density = true;

    render_request.custom_layer = if let Some(custom_layer) = request
        .features
        .as_ref()
        .and_then(|features| features.custom_layer.as_ref())
    {
        let glow_width = custom_layer.glow_width.unwrap_or(DEFAULT_GLOW_WIDTH);

        if !(glow_width.is_finite() && glow_width >= 0.0) {
            return bad_request();
        }

        if let Some(label_size) = custom_layer.label_size
            && !(label_size.is_finite() && label_size > 0.0)
        {
            return bad_request();
        }

        let glow_color = match custom_layer
            .glow_color
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(s) => match parse_glow(s) {
                Some(color) => Some(Glow {
                    color,
                    width: glow_width,
                }),
                None => return bad_request(),
            },
            None => None,
        };

        let label_color = match custom_layer
            .label_color
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(s) => match parse_glow(s) {
                Some(color) => Some((color.r(), color.g(), color.b())),
                None => return bad_request(),
            },
            None => None,
        };

        let label_style = LabelStyle {
            color: label_color,
            weight: custom_layer.label_weight.map(Weight),
            size: custom_layer.label_size.or(Some(DEFAULT_LABEL_SIZE)),
        };

        match serde_json::from_value::<GeoJson>(custom_layer.feature_collection.clone())
            .map_err(|_err| "error parsing geojson")
            .and_then(geojson_to_features)
        {
            Ok(features) => Some(CustomLayer {
                features,
                order: custom_layer
                    .feature_collection_order
                    .unwrap_or(CustomLayerOrder::Topmost),
                glow_color,
                label_style,
            }),
            Err(_) => return bad_request(),
        }
    } else {
        None
    };

    let credits_over_limit = request
        .decorations
        .as_ref()
        .and_then(|d| d.attribution.as_ref())
        .is_some_and(|a| !a.within_limits());

    let legend_over_limit = request
        .decorations
        .as_ref()
        .and_then(|d| d.legend.as_ref())
        .is_some_and(|l| !l.within_limits());

    if credits_over_limit || legend_over_limit {
        return bad_request();
    }

    render_request.decorations = request.decorations.as_ref().and_then(|d| {
        let trimmed = |s: &Option<String>| {
            s.as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
        };

        let scale_bar = d.scale_bar.unwrap_or(false);
        let north_arrow = trimmed(&d.north_arrow);

        let attribution = d.attribution.as_ref().map(|a| AttributionDecoration {
            extra: a
                .extra
                .iter()
                .map(|credit| single_line(credit))
                .filter(|credit| !credit.is_empty())
                .collect(),
            catalog: state.licenses.titles(),
            overrides: a
                .titles
                .iter()
                .map(|(code, title)| (code.trim().to_owned(), single_line(title)))
                .filter(|(_, title)| !title.is_empty())
                .collect(),
            // Filled in once the background's tiles are in.
            background: Vec::new(),
        });

        let legend = d.legend.as_ref().map(|l| LegendDecoration {
            title: trimmed(&l.title).map(|title| single_line(&title)),
            categories: labels(&l.categories),
            items: labels(&l.items),
        });

        if !scale_bar
            && north_arrow.is_none()
            && attribution.is_none()
            && legend.is_none()
            && d.logo.is_none()
        {
            return None;
        }

        Some(Decorations {
            scale_bar,
            north_arrow,
            attribution,
            legend,
            logo: d.logo,
            // Center latitude of the original WGS84 bbox, used to correct the
            // Web-Mercator scale for the scale bar.
            center_lat: f64::midpoint(request.bbox[1], request.bbox[3]),
        })
    });

    spawn_export_job(
        &state,
        token.clone(),
        ExportOutput {
            file_path,
            filename,
            content_type,
        },
        render_request,
        background,
    )
    .await;

    Response::builder()
        .status(StatusCode::OK)
        .header("Content-Type", "application/json")
        .body(Body::from(json!({ "token": token }).to_string()))
        .expect("token body")
}

pub async fn head(
    State(state): State<AppState>,
    Query(query): Query<TokenQuery>,
) -> Response<Body> {
    let Some(job) = get_job(&state, &query.token).await else {
        return not_found();
    };

    let _poller = PollerGuard::new(&job);

    match wait_job(&job).await {
        Ok(credits) => credits
            .headers(Response::builder().status(StatusCode::OK))
            .body(Body::empty())
            .expect("head body"),
        Err(err) => Response::builder()
            .status(err.status_code())
            .body(Body::empty())
            .expect("head error body"),
    }
}

pub async fn get(State(state): State<AppState>, Query(query): Query<TokenQuery>) -> Response<Body> {
    let Some(job) = get_job(&state, &query.token).await else {
        return not_found();
    };

    let _poller = PollerGuard::new(&job);

    let credits = match wait_job(&job).await {
        Ok(credits) => credits,
        Err(err) => {
            return Response::builder()
                .status(err.status_code())
                .body(Body::empty())
                .expect("get error body");
        }
    };

    let file = match fs::File::open(&job.output.file_path).await {
        Ok(file) => file,
        // Retention can drop the file between the lookup and here; the token is
        // on its way out either way, so answer as if it had already expired.
        Err(err) if err.kind() == ErrorKind::NotFound => return not_found(),
        Err(err) => {
            eprintln!("export file unreadable: {err}");

            return Response::builder()
                .status(StatusCode::INTERNAL_SERVER_ERROR)
                .body(Body::empty())
                .expect("read error body");
        }
    };

    let stream = ReaderStream::new(file);
    let body = Body::from_stream(stream);

    credits
        .headers(
            Response::builder()
                .status(StatusCode::OK)
                .header("Content-Type", job.output.content_type)
                .header(
                    "Content-Disposition",
                    format!("attachment; filename=\"{}\"", job.output.filename),
                ),
        )
        .body(body)
        .expect("download body")
}

pub async fn delete(
    State(state): State<AppState>,
    Query(query): Query<TokenQuery>,
) -> Response<Body> {
    let job = {
        let mut jobs = state.export_state.jobs.lock().await;

        jobs.remove(&query.token)
    };

    let Some(job) = job else {
        return not_found();
    };

    // Cancelling lets the job wind itself down; the file goes with it. Aborting
    // the task here would race the render instead: the write is a blocking op
    // that no cancellation stops, so it would recreate a file removed here.
    let _ = job.cancel.send(true);

    Response::builder()
        .status(StatusCode::NO_CONTENT)
        .body(Body::empty())
        .expect("delete body")
}

/// Labels by key, each on one line, the empty ones dropped.
fn labels(labels: &HashMap<String, String>) -> HashMap<String, String> {
    labels
        .iter()
        .map(|(key, label)| (key.trim().to_owned(), single_line(label)))
        .filter(|(_, label)| !label.is_empty())
        .collect()
}

/// A credit as one drawn line. `draw_text` honours an embedded newline while
/// the wrap measures only the widest part, so a caller could otherwise push the
/// block off the canvas. No-break spaces are left alone — the credits use them.
fn single_line(text: &str) -> String {
    text.chars()
        .map(|c| {
            if c.is_control() || c == '\u{2028}' || c == '\u{2029}' {
                ' '
            } else {
                c
            }
        })
        .collect::<String>()
        .split(' ')
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

fn generate_token() -> String {
    let mut bytes = [0_u8; 16];

    rand::rngs::SysRng
        .try_fill_bytes(&mut bytes)
        .expect("os rng error");

    bytes.iter().fold(String::new(), |mut out, b| {
        let _ = write!(out, "{b:02x}");
        out
    })
}

/// `quality` reaches the lossy formats only. An export is a file someone keeps,
/// so plain `webp` is the lossless one and asking for loss is explicit.
///
/// The raster names, their defaults and the quality rule belong to
/// [`ImageFormat::parse`]; only the vector formats and the `jpg` spelling of the
/// extension are the export's own.
fn parse_format(
    format: Option<&str>,
    quality: Option<f32>,
) -> Result<(ImageFormat, &'static str, &'static str), Box<Response<Body>>> {
    let format = format.unwrap_or("pdf");

    match format {
        "pdf" => return Ok((ImageFormat::Pdf, "pdf", "application/pdf")),
        "svg" => return Ok((ImageFormat::Svg, "svg", "image/svg+xml")),
        _ => {}
    }

    // Quality is documented as ignored by the lossless formats, so they are not
    // told it — `from_parts` would otherwise refuse them.
    let quality = quality.filter(|_| ImageFormat::is_lossy(format));

    let parsed = ImageFormat::from_parts(format, quality)
        .ok_or_else(|| Box::new(bad_request()))?
        .map_err(|_| Box::new(bad_request()))?;

    let ext = if format == "jpg" {
        "jpg"
    } else {
        parsed.extension()
    };

    Ok((parsed, ext, parsed.content_type()))
}

/// Parse a CSS color string (hex `#rgb`/`#rrggbb`/`#rrggbbaa` or
/// `rgb()`/`rgba()`) into an `RgbRatio`, whose alpha carries the glow opacity.
fn parse_glow(s: &str) -> Option<RgbRatio> {
    Rgb::from_hex_str(s)
        .or_else(|_| s.parse::<Rgb>())
        .ok()
        .map(|rgb| rgb.as_ratio())
}

fn geojson_to_features(geojson: GeoJson) -> Result<Vec<Feature>, &'static str> {
    match geojson {
        GeoJson::FeatureCollection(collection) => Ok(collection.features),
        GeoJson::Feature(feature) => Ok(vec![feature]),
        GeoJson::Geometry(_) => Err("unsupported geojson"),
    }
}

fn bbox4326_to_3857(bbox: [f64; 4]) -> [f64; 4] {
    let (min_x, min_y) = lon_lat_to_3857(bbox[0], bbox[1]);
    let (max_x, max_y) = lon_lat_to_3857(bbox[2], bbox[3]);
    [min_x, min_y, max_x, max_y]
}

fn lon_lat_to_3857(lon: f64, lat: f64) -> (f64, f64) {
    const EARTH_RADIUS: f64 = 6_378_137.0;
    const MAX_LAT: f64 = 85.051_128_78;

    let clamped_lat = lat.clamp(-MAX_LAT, MAX_LAT);
    let x = (lon.to_radians()) * EARTH_RADIUS;
    let y = (clamped_lat.to_radians() / 2.0 + std::f64::consts::FRAC_PI_4)
        .tan()
        .ln()
        * EARTH_RADIUS;

    (x, y)
}

struct PollerGuard<'a> {
    job: &'a ExportJob,
}

impl<'a> PollerGuard<'a> {
    fn new(job: &'a ExportJob) -> Self {
        job.poller_count.fetch_add(1, Ordering::SeqCst);
        job.poller_change.notify_waiters();
        Self { job }
    }
}

impl Drop for PollerGuard<'_> {
    fn drop(&mut self) {
        self.job.poller_count.fetch_sub(1, Ordering::SeqCst);
        self.job.poller_change.notify_waiters();
    }
}

/// Spawns the render and the job's own wind-down: a client that has taken its
/// file deletes the job, and `retention` is the backstop for one that never
/// comes back, without which the map would grow for the life of the process.
async fn spawn_export_job(
    state: &AppState,
    token: String,
    output: ExportOutput,
    request: RenderRequest,
    background: Option<ExportBackground>,
) {
    let (cancel, mut cancel_rx) = watch::channel(false);

    let job = Arc::new(ExportJob {
        token,
        output,
        status: Mutex::new(ExportStatus::Pending),
        notify: Notify::new(),
        poller_count: AtomicUsize::new(0),
        poller_change: Notify::new(),
        cancel,
    });

    // Register before the task starts. The task drops the job by token, and a
    // short retention would otherwise let it run before this insert, stranding
    // an entry whose file is already gone.
    let key = job.token.clone();
    let entry = Arc::clone(&job);

    state.export_state.jobs.lock().await.insert(key, entry);

    let export_state = Arc::clone(&state.export_state);
    let worker_pool = Arc::clone(&state.render_worker_pool);

    tokio::spawn(async move {
        let result = match wait_for_permit(&job, &export_state, &mut cancel_rx).await {
            Some(_permit) => {
                // Only the download is cut short: the render ends in a blocking
                // write that no cancellation stops.
                let prepared = tokio::select! {
                    prepared = with_background(&export_state.http, request, background) => prepared,
                    () = cancelled(&mut cancel_rx) => Err(ExportError::Abandoned),
                };

                match prepared {
                    Ok((request, background)) => {
                        run_export(worker_pool, &job.output.file_path, request)
                            .await
                            .map(|attribution| ExportCredits {
                                attribution,
                                background,
                            })
                            .map_err(|err| {
                                eprintln!("export render failed: {err}");
                                ExportError::Render
                            })
                    }
                    Err(err) => Err(err),
                }
            }
            None => Err(ExportError::Abandoned),
        };

        let mut guard = job.status.lock().await;
        *guard = ExportStatus::Done(result);
        drop(guard);
        job.notify.notify_waiters();

        tokio::select! {
            () = sleep(export_state.retention) => {}
            () = cancelled(&mut cancel_rx) => {}
        }

        export_state.jobs.lock().await.remove(&job.token);
    });
}

/// Resolves once the job is cancelled. The task holds the job, and with it the
/// sender, so the channel cannot close while this is awaited.
async fn cancelled(cancel: &mut watch::Receiver<bool>) {
    let _ = cancel.wait_for(|cancelled| *cancelled).await;
}

async fn wait_for_permit(
    job: &ExportJob,
    export_state: &ExportState,
    cancel: &mut watch::Receiver<bool>,
) -> Option<tokio::sync::OwnedSemaphorePermit> {
    // Abandon the job once no client has been actively polling for
    // `abandon_grace`. The grace also covers the gap between POST and
    // the client's first poll. The `acquire_owned` future is kept alive
    // throughout so the job keeps its FIFO position in the wait queue.
    let watchdog = async {
        loop {
            // Subscribe before reading state to avoid missing a change
            // notification that arrives between the check and the await.
            let changed = job.poller_change.notified();
            tokio::pin!(changed);
            changed.as_mut().enable();

            if job.poller_count.load(Ordering::SeqCst) > 0 {
                changed.await;
                continue;
            }

            tokio::select! {
                () = sleep(export_state.abandon_grace) => return,
                () = &mut changed => {}
            }
        }
    };

    tokio::select! {
        res = export_state.semaphore.clone().acquire_owned() => res.ok(),
        () = watchdog => None,
        () = cancelled(cancel) => None,
    }
}

/// The request with its background fetched and credited, and the background's
/// codes for the response.
async fn with_background(
    http: &reqwest::Client,
    mut request: RenderRequest,
    background: Option<ExportBackground>,
) -> Result<(RenderRequest, Option<String>), ExportError> {
    let Some(background) = background else {
        return Ok((request, None));
    };

    let (image, credits) = background
        .fetch(http, request.bbox, request.zoom, request.scale)
        .await
        .map_err(|err| {
            eprintln!("export background failed: {err}");
            ExportError::Background
        })?;

    request.background = Some(image);

    if let Some(attribution) = request
        .decorations
        .as_mut()
        .and_then(|decorations| decorations.attribution.as_mut())
    {
        attribution.background = credits.titles.iter().map(|t| single_line(t)).collect();
    }

    let codes = credits.codes.into_iter().collect::<Vec<_>>().join(",");

    Ok((request, Some(codes)))
}

async fn run_export(
    worker_pool: Arc<RenderWorkerPool>,
    file_path: &Path,
    request: RenderRequest,
) -> Result<Attribution, String> {
    let image = worker_pool
        .render(request)
        .await
        .map_err(|err| err.to_string())?;

    fs::write(&file_path, image.bytes)
        .await
        .map_err(|err| err.to_string())?;

    Ok(image.attribution)
}

async fn get_job(state: &AppState, token: &str) -> Option<Arc<ExportJob>> {
    let jobs = state.export_state.jobs.lock().await;
    jobs.get(token).cloned()
}

async fn wait_job(job: &ExportJob) -> Result<ExportCredits, ExportError> {
    loop {
        let notified = {
            let guard = job.status.lock().await;

            match &*guard {
                ExportStatus::Pending => job.notify.notified(),
                ExportStatus::Done(result) => return result.clone(),
            }
        };

        notified.await;
    }
}

/// Whether `authorization` belongs to a premium account, by `auth_url`'s answer.
async fn is_premium(http: &reqwest::Client, auth_url: &str, authorization: Option<&str>) -> bool {
    let Some(authorization) = authorization else {
        return false;
    };

    match http
        .get(auth_url)
        .header(reqwest::header::AUTHORIZATION, authorization)
        .send()
        .await
    {
        Ok(res) => res.status().is_success(),
        Err(err) => {
            eprintln!("export premium check failed: {err}");

            false
        }
    }
}

fn bad_request() -> Response<Body> {
    Response::builder()
        .status(StatusCode::BAD_REQUEST)
        .body(Body::empty())
        .expect("bad request body")
}

fn not_found() -> Response<Body> {
    Response::builder()
        .status(StatusCode::NOT_FOUND)
        .body(Body::empty())
        .expect("not found body")
}
