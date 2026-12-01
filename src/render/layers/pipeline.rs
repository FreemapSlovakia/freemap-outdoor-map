use crate::render::colors::ContextExt;
use crate::render::draw::graded_dots;
use crate::render::projectable::TileProjectable;
use crate::render::render_request::CustomLayer;
use crate::render::{
    ContourCountries, CustomLayerOrder, FeatureLineMaskCountries, HillshadingHierarchy, Layers,
    PlaceTypeOverrides, RenderLayer, colors,
};
use crate::render::{
    Feature, ImageFormat,
    attribution::Attribution,
    collision::Collision,
    ctx::Ctx,
    db_pool_stats,
    layer_render_error::{LayerRenderError, LayerRenderResult},
    layers,
    layers::hillshading_datasets::HillshadingDatasets,
    legend::LegendPresence,
    projectable::TileProjector,
    render_request::RenderRequest,
    size::Size,
    svg_repo::SvgRepo,
};
use cairo::{Context, Surface};
use deadpool_postgres::Pool;
use futures_util::FutureExt;
use futures_util::future::BoxFuture;
use geo::Geometry;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use thiserror::Error;
use tokio::runtime::Handle;
use tokio::task::JoinHandle;
use tokio_postgres::Row;

#[derive(Error, Debug)]
pub enum RenderError {
    #[error("Failed to render \"{layer}\": {source}")]
    Layer {
        layer: &'static str,
        #[source]
        source: LayerRenderError,
    },

    #[error("Cairo error: {0}")]
    Cairo(#[from] cairo::Error),

    #[error("Render task panicked")]
    TaskPanic,

    #[error("DB pool error: {0}")]
    Pool(#[from] deadpool_postgres::PoolError),
}

impl RenderError {
    pub const fn new(layer: &'static str, source: LayerRenderError) -> Self {
        Self::Layer { layer, source }
    }
}

trait WithLayer<T> {
    fn with_layer(self, layer: &'static str) -> Result<T, RenderError>;
}

impl<T> WithLayer<T> for Result<T, LayerRenderError> {
    fn with_layer(self, layer: &'static str) -> Result<T, RenderError> {
        self.map_err(|err| RenderError::new(layer, err))
    }
}

struct Params<'p, 'ctx> {
    collision: &'p mut Collision<'ctx>,
    svg_repo: &'p mut SvgRepo,
    hsd: Option<&'p HillshadingDatasets>,
}

/// Renders a layer from its (already fetched) features.
type LayerRenderFn<'a> = Box<dyn FnOnce(Vec<Feature>, Params) -> LayerRenderResult + 'a>;

/// Renders one stage from features borrowed from a shared query result.
type SharedRenderFn<'a> = Box<dyn FnOnce(&[Feature], Params) -> LayerRenderResult + 'a>;

/// Render-only step that needs no features.
type PushFn<'a> = Box<dyn FnOnce(Params) -> Result<(), RenderError> + 'a>;

/// The tokio task running a layer's DB query, until its rows are awaited.
type FeatureQueryHandle = JoinHandle<Result<Vec<Feature>, LayerRenderError>>;

/// A single query result reused across multiple render stages (e.g. `feature_lines`,
/// drawn up to 5× in different draw-order positions from one DB fetch). The first
/// stage to run awaits the query and caches the rows; the rest borrow them.
type SharedQueryFn = Box<
    dyn FnOnce(
            Arc<Ctx>,
            deadpool_postgres::Object,
        ) -> BoxFuture<'static, Result<Vec<Row>, tokio_postgres::Error>>
        + Send,
>;

/// A query several render stages read. It is spawned by the first stage that
/// registers and turns out to be enabled, not at the point the query is
/// declared: an overlay can keep one stage of a group while dropping the rest,
/// and the query should follow the stages rather than the group it is named
/// after. Registration all happens before anything runs, so the spawn is no
/// less parallel for being deferred.
struct SharedSlot {
    name: &'static str,
    query: RefCell<Option<SharedQueryFn>>,
    jh: RefCell<Option<FeatureQueryHandle>>,
    features: RefCell<Option<Vec<Feature>>>,
}

enum PendingLayer<'a> {
    /// A DB query running as its own tokio task (own pool connection → true parallelism).
    Query {
        name: &'static str,
        jh: FeatureQueryHandle,
        render_fn: LayerRenderFn<'a>,
    },
    /// One of several render stages sharing a single `SharedSlot` query result.
    Shared {
        name: &'static str,
        slot: Rc<SharedSlot>,
        render_fn: SharedRenderFn<'a>,
    },
    /// Render-only step (`push_group`, `pop_group`, `blur_edges`, custom, …)
    Push(PushFn<'a>),
    /// Legend path: features pre-built, render directly.
    Legend {
        name: &'static str,
        features: Vec<Feature>,
        render_fn: LayerRenderFn<'a>,
    },
}

/// Which [`RenderLayer`]s switch the layer registered under `key` on or off.
///
/// `None` means the key names nothing switchable, so the stage follows the base
/// map. An explicit `Some(&[])` says the same for a key that would otherwise
/// inherit its legend group's arm — a label layer filed under the fill it
/// labels, which an overlay wants kept when the fill goes.
fn key_layers(key: &str) -> Option<&'static [RenderLayer]> {
    use RenderLayer as L;

    Some(match key {
        "sea" => &[L::Sea],
        "landcovers" => &[L::Landcover],
        "water_areas" => &[L::WaterAreas],
        "buildings" => &[L::Buildings],
        "pier_areas" => &[L::PierAreas],
        "bridge_areas" => &[L::BridgeAreas],
        "solar_power_plants" => &[L::SolarPlants],
        "trees" => &[L::Trees],
        // Names, not the fill they are filed under for the legend.
        "landcover_names" | "water_area_names" | "winter_sports_boundaries" => &[],
        // Cut bridges and buildings out of the shading and the contours alike.
        "bridges_for_shading" | "buildings_for_shading" => &[L::Shading, L::Contours],
        "contours" => &[L::Contours],
        "geonames" => &[L::Geonames],
        "country_borders" => &[L::CountryBorders],
        "country_names" => &[L::CountryNames],
        "sac_scale" => &[L::SacScale],
        "smoothness" => &[L::Smoothness],
        "mtb_scale" => &[L::MtbScale],
        "piste_difficulty" => &[L::PisteDifficulty],
        "via_ferrata_scale" => &[L::ViaFerrataScale],
        "waymarking" => &[L::Waymarking],
        "routes" => &[
            L::RoutesHiking,
            L::RoutesHikingKst,
            L::RoutesHorse,
            L::RoutesBicycle,
            L::RoutesSki,
        ],
        _ => return None,
    })
}

/// Whether the layer registered under `name` (filed under `legend_key`) draws.
///
/// One rule for every stage: a stage draws when any [`RenderLayer`] its key
/// covers is drawn, and a stage whose key covers nothing is the map's own, drawn
/// whenever the base map is. `Layers::draws` is what separates an extra the
/// request asked for from a base layer it did not take away.
///
/// The layer's own name is asked first and its legend group only as a fallback,
/// so a stage can opt out of the group it is filed under. Contours rely on the
/// fallback: their names are per-country.
///
/// Kept apart from [`Prefetcher`] so the legend can ask the same question of a
/// variant's selection without building a pipeline.
pub fn key_enabled(selection: &Layers, name: &str, legend_key: &str) -> bool {
    match key_layers(name).or_else(|| key_layers(legend_key)) {
        Some(layers) if !layers.is_empty() => layers.iter().any(|layer| selection.draws(*layer)),
        _ => selection.base_map,
    }
}

struct Prefetcher<'a> {
    pool: Pool,
    handle: Handle,
    ctx: Arc<Ctx>,
    selection: Layers,
    layers: Vec<PendingLayer<'a>>,
}

impl<'a> Prefetcher<'a> {
    const fn new(pool: Pool, handle: Handle, ctx: Arc<Ctx>, selection: Layers) -> Self {
        Self {
            pool,
            handle,
            ctx,
            selection,
            layers: Vec::new(),
        }
    }

    /// See [`key_enabled`].
    fn enabled(&self, name: &str, legend_key: &str) -> bool {
        key_enabled(&self.selection, name, legend_key)
    }

    /// Add a layer with a DB query.
    /// Each query spawns its own tokio task with its own pool connection,
    /// so all queries run in parallel on the DB.
    fn add(
        &mut self,
        name: &'static str,
        legend_name: Option<&'static str>,
        query_fn: impl FnOnce(
            Arc<Ctx>,
            deadpool_postgres::Object,
        ) -> BoxFuture<'static, Result<Vec<Row>, tokio_postgres::Error>>
        + Send
        + 'static,
        render_fn: impl FnOnce(Vec<Feature>, Params) -> LayerRenderResult + 'a,
    ) {
        self.add_gated(name, legend_name, true, query_fn, render_fn);
    }

    /// A query the pipeline needs for its own sake rather than to draw with, so
    /// no layer selection may switch it off.
    fn add_ungated(
        &mut self,
        name: &'static str,
        query_fn: impl FnOnce(
            Arc<Ctx>,
            deadpool_postgres::Object,
        ) -> BoxFuture<'static, Result<Vec<Row>, tokio_postgres::Error>>
        + Send
        + 'static,
        render_fn: impl FnOnce(Vec<Feature>, Params) -> LayerRenderResult + 'a,
    ) {
        self.add_gated(name, None, false, query_fn, render_fn);
    }

    fn add_gated(
        &mut self,
        name: &'static str,
        legend_name: Option<&'static str>,
        gated: bool,
        query_fn: impl FnOnce(
            Arc<Ctx>,
            deadpool_postgres::Object,
        ) -> BoxFuture<'static, Result<Vec<Row>, tokio_postgres::Error>>
        + Send
        + 'static,
        render_fn: impl FnOnce(Vec<Feature>, Params) -> LayerRenderResult + 'a,
    ) {
        if let Some(ref legend) = self.ctx.legend {
            let key = legend_name.unwrap_or(name);

            if let Some(legend) = legend.get(key) {
                let features = legend
                    .iter()
                    .map(|props| Feature::LegendData(props.clone()))
                    .collect();

                self.layers.push(PendingLayer::Legend {
                    name,
                    features,
                    render_fn: Box::new(render_fn),
                });
            }

            return;
        }

        if gated && !self.enabled(name, legend_name.unwrap_or(name)) {
            return;
        }

        let pool = self.pool.clone();
        let ctx = self.ctx.clone();

        let jh = self.handle.spawn(async move {
            let conn = db_pool_stats::get(&pool, name)
                .await
                .map_err(LayerRenderError::from)?;
            let rows = query_fn(ctx, conn).await.map_err(LayerRenderError::from)?;
            Ok::<Vec<Feature>, LayerRenderError>(rows.into_iter().map(Feature::from).collect())
        });

        self.layers.push(PendingLayer::Query {
            name,
            jh,
            render_fn: Box::new(render_fn),
        });
    }

    /// Declare a query whose rows are shared by several render stages via
    /// [`add_shared`]. Returns `None` in legend mode (no DB query is run; stages
    /// fall back to legend data).
    fn shared_query(
        &self,
        name: &'static str,
        query_fn: impl FnOnce(
            Arc<Ctx>,
            deadpool_postgres::Object,
        ) -> BoxFuture<'static, Result<Vec<Row>, tokio_postgres::Error>>
        + Send
        + 'static,
    ) -> Option<Rc<SharedSlot>> {
        if self.ctx.legend.is_some() {
            return None;
        }

        Some(Rc::new(SharedSlot {
            name,
            query: RefCell::new(Some(Box::new(query_fn))),
            jh: RefCell::new(None),
            features: RefCell::new(None),
        }))
    }

    /// Start a shared query, unless an earlier stage already did.
    fn spawn_shared(&self, slot: &SharedSlot) {
        let Some(query_fn) = slot.query.borrow_mut().take() else {
            return;
        };

        let pool = self.pool.clone();
        let ctx = self.ctx.clone();
        let name = slot.name;

        let jh = self.handle.spawn(async move {
            let conn = db_pool_stats::get(&pool, name)
                .await
                .map_err(LayerRenderError::from)?;
            let rows = query_fn(ctx, conn).await.map_err(LayerRenderError::from)?;
            Ok::<Vec<Feature>, LayerRenderError>(rows.into_iter().map(Feature::from).collect())
        });

        *slot.jh.borrow_mut() = Some(jh);
    }

    /// Add a render stage that draws from a [`shared_query`] result.
    /// `slot` is `None` in legend mode, in which case the stage renders the legend
    /// features for `legend_name` (matching [`add`]'s behavior).
    fn add_shared(
        &mut self,
        name: &'static str,
        legend_name: &'static str,
        slot: Option<&Rc<SharedSlot>>,
        render_fn: impl FnOnce(&[Feature], Params) -> LayerRenderResult + 'a,
    ) {
        if let Some(ref legend) = self.ctx.legend {
            if let Some(legend) = legend.get(legend_name) {
                let features = legend
                    .iter()
                    .map(|props| Feature::LegendData(props.clone()))
                    .collect();

                self.layers.push(PendingLayer::Legend {
                    name,
                    features,
                    render_fn: Box::new(move |features, params| render_fn(&features, params)),
                });
            }

            return;
        }

        if !self.enabled(name, legend_name) {
            return;
        }

        let slot = slot
            .cloned()
            .expect("shared slot must be present outside legend mode");

        self.spawn_shared(&slot);

        self.layers.push(PendingLayer::Shared {
            name,
            slot,
            render_fn: Box::new(render_fn),
        });
    }

    fn push(&mut self, render_fn: impl FnOnce(Params) -> Result<(), RenderError> + 'a) {
        self.layers.push(PendingLayer::Push(Box::new(render_fn)));
    }

    fn run(
        self,
        context: &Context,
        svg_repo: &mut SvgRepo,
        hsd: Option<&HillshadingDatasets>,
        collision: &mut Collision,
        mut presence: Option<&mut LegendPresence>,
    ) -> Result<(), RenderError> {
        self.handle.block_on(async move {
            for layer in self.layers {
                let params = Params {
                    collision,
                    svg_repo,
                    hsd,
                };

                match layer {
                    PendingLayer::Query {
                        name,
                        jh,
                        render_fn,
                    } => {
                        // Awaiting in order: while we wait for this result, all other tasks
                        // are running in parallel on the tokio executor.
                        let features = jh
                            .await
                            .map_err(|_| RenderError::TaskPanic)?
                            .with_layer(name)?;

                        if let Some(presence) = presence.as_deref_mut() {
                            presence.observe(name, &features);
                        }

                        isolated(context, || render_fn(features, params)).with_layer(name)?;
                    }
                    PendingLayer::Shared {
                        name,
                        slot,
                        render_fn,
                    } => {
                        // The first stage to run awaits the shared query and caches the
                        // rows; later stages reuse them without another round-trip.
                        if slot.features.borrow().is_none() {
                            let jh = slot
                                .jh
                                .borrow_mut()
                                .take()
                                .expect("shared query handle present");

                            let features = jh
                                .await
                                .map_err(|_| RenderError::TaskPanic)?
                                .with_layer(name)?;

                            if let Some(presence) = presence.as_deref_mut() {
                                presence.observe(slot.name, &features);
                            }

                            *slot.features.borrow_mut() = Some(features);
                        }

                        let guard = slot.features.borrow();
                        let features = guard.as_deref().expect("shared features present");

                        isolated(context, || render_fn(features, params)).with_layer(name)?;
                    }
                    PendingLayer::Legend {
                        name,
                        features,
                        render_fn,
                    } => {
                        isolated(context, || render_fn(features, params)).with_layer(name)?;
                    }
                    // Not isolated: push stages open and close groups spanning other stages.
                    PendingLayer::Push(f) => {
                        f(params)?;
                    }
                }
            }

            Ok(())
        })
    }
}

/// Runs a layer between `save` and `restore`, so the cairo state it leaves behind
/// cannot reach the next layer.
fn isolated(context: &Context, render_fn: impl FnOnce() -> LayerRenderResult) -> LayerRenderResult {
    context.save()?;
    render_fn()?;
    context.restore()?;

    Ok(())
}

/// Optional hillshading / contour inputs threaded through the render pipeline.
pub struct Shading<'a> {
    pub hierarchy: Option<&'a HillshadingHierarchy>,
    pub contour_countries: Option<&'a ContourCountries>,
    pub feature_line_mask_countries: Option<&'a FeatureLineMaskCountries>,
    pub datasets: Option<&'a HillshadingDatasets>,
}

#[allow(clippy::too_many_arguments)]
pub fn render(
    surface: &Surface,
    request: &RenderRequest,
    shading: Shading,
    place_type_overrides: Option<Arc<PlaceTypeOverrides>>,
    pool: Pool,
    handle: Handle,
    size: Size<u32>,
    svg_repo: &mut SvgRepo,
    presence: Option<&mut LegendPresence>,
) -> Result<Attribution, RenderError> {
    let _span = tracy_client::span!("render_tile::draw");

    let bbox = request.bbox;

    let context = &Context::new(surface)?;

    // Mapnik's default; cairo's 10 lets miter spikes reach 10x the half width.
    context.set_miter_limit(4.0);

    let scale = request.scale;

    #[allow(clippy::float_cmp)] // exact identity check: skip transform when scale is 1.0
    if scale != 1.0 {
        context.scale(scale, scale);
    }

    let zoom = request.zoom;

    let to_render = &request.layers;

    let do_shading = to_render.draws(RenderLayer::Shading) && shading.hierarchy.is_some();

    let feature_line_mask_countries = shading
        .feature_line_mask_countries
        .map_or(&[] as &[String], FeatureLineMaskCountries::countries);

    let do_contours = to_render.draws(RenderLayer::Contours)
        && shading.hierarchy.is_some()
        && shading.contour_countries.is_some();

    let legend = request.legend.clone();

    let ctx = Arc::new(Ctx {
        bbox,
        size,
        zoom,
        tile_projector: TileProjector::new(bbox, size),
        scale,
        legend,
        refs_by_kind: presence.is_some(),
        place_type_overrides,
    });

    // Filled in by the layers that know which dataset a pixel came from; the
    // shading/contour step is the only one, since everything else is OSM.
    let attribution: Rc<RefCell<Attribution>> = Rc::default();

    let coverage_geometry = if ctx.legend.is_none()
        && request.layers.is_whole_map()
        && matches!(
            request.format,
            ImageFormat::Jpeg(_) | ImageFormat::Png | ImageFormat::Webp(_)
        )
        && let Some(ref coverage_geometry) = request.coverage_geometry
    {
        context.set_source_rgb(0.82, 0.80, 0.78);
        context.paint().expect("context painted");

        context.push_group();

        Some(coverage_geometry)
    } else {
        None
    };

    let mut prefetcher = Prefetcher::new(pool, handle, ctx.clone(), request.layers.clone());

    let cutlines = to_render.draws(RenderLayer::Cutlines);

    // Built from the land and water the sea and water fills project anyway.
    let dry_land: Rc<RefCell<Option<layers::dry_land::DryLand>>> = Rc::default();

    let label_margin = do_contours && zoom >= layers::contours::LABEL_MIN_ZOOM;

    let draw_sea = to_render.draws(RenderLayer::Sea);

    // The sea layer is also the only producer of `dry_land`, which masks shading
    // and contours off the water. An overlay that drops the fill but keeps the
    // contours still needs the mask, so the stage runs under a name with no arm
    // of its own and renders nothing.
    if request.legend.is_none() && (draw_sea || do_shading || do_contours) {
        let margin = if label_margin {
            layers::dry_land::LABEL_MARGIN_PX
        } else {
            2.0
        };

        let dry_land = dry_land.clone();
        let ctx_ref = &ctx;

        // The surrounding condition already decided this runs, and `draw_sea`
        // decides whether it paints, so it does not go through the layer gate a
        // second time — which would drop the mask-only case.
        prefetcher.add_ungated(
            "sea",
            move |ctx, conn| async move { layers::sea::query(&ctx, &conn, margin).await }.boxed(),
            move |rows, _params| {
                let land = layers::sea::project(ctx_ref, &rows)?;

                if draw_sea {
                    layers::sea::render(context, &land)?;
                }

                if (do_shading || do_contours) && zoom >= layers::dry_land::MIN_ZOOM {
                    *dry_land.borrow_mut() = Some(layers::dry_land::DryLand::new(land));
                }

                Ok(())
            },
        );
    }

    // Landcovers are drawn in two stages: the fills here, and the ski resort boundaries
    // much later, above the lines (cutlines in particular) that would cover them.
    let landcover_slot = prefetcher.shared_query("landcovers", |ctx, conn| {
        async move { layers::landcover::query(&ctx, &conn).await }.boxed()
    });

    prefetcher.add_shared(
        "landcovers",
        "landcovers",
        landcover_slot.as_ref(),
        |rows, params| layers::landcover::render(&ctx, context, rows, params.svg_repo),
    );

    // feature_lines is drawn in up to 5 stages at different points in the draw order,
    // but the query is identical for all of them, so fetch it once and let each stage
    // borrow the cached rows. The lowest stage gate is zoom 11 (stage 3).
    let feature_lines_slot = if zoom >= 11 {
        prefetcher.shared_query("feature_lines", move |ctx, conn| {
            async move { layers::feature_lines::query(&ctx, &conn, cutlines).await }.boxed()
        })
    } else {
        None
    };

    if zoom >= 13 {
        prefetcher.add_shared(
            "feature_lines_1",
            "feature_lines",
            feature_lines_slot.as_ref(),
            |rows, params| {
                layers::feature_lines::render(&ctx, context, 1, rows, params.svg_repo, None)
            },
        );
    }

    prefetcher.add(
        "water_lines",
        None,
        |ctx, conn| async move { layers::water_lines::query(&ctx, &conn).await }.boxed(),
        |rows, params| layers::water_lines::render(&ctx, context, rows, params.svg_repo),
    );

    let water_margin = if label_margin {
        layers::dry_land::LABEL_MARGIN_PX
    } else {
        0.0
    };

    let dry_land_for_water = dry_land.clone();
    let ctx_ref = &ctx;

    prefetcher.add(
        "water_areas",
        None,
        move |ctx, conn| {
            async move { layers::water_areas::query(&ctx, &conn, water_margin).await }.boxed()
        },
        move |rows, _params| {
            let permanent = layers::water_areas::render(ctx_ref, context, &rows)?;

            if let Some(dry_land) = dry_land_for_water.borrow_mut().as_mut() {
                dry_land.set_water(permanent);
            }

            Ok(())
        },
    );

    if zoom >= 14 {
        prefetcher.add(
            "pier_areas",
            None,
            |ctx, conn| async move { layers::pier_areas::query(&ctx, &conn).await }.boxed(),
            |rows, _params| layers::pier_areas::render(&ctx, context, rows),
        );
    }

    let bridge_areas_slot = if zoom >= 15 {
        prefetcher.shared_query("bridge_areas", |ctx, conn| {
            async move { layers::bridge_areas::query(&ctx, &conn).await }.boxed()
        })
    } else {
        None
    };

    if zoom >= 15 {
        prefetcher.add_shared(
            "bridge_areas",
            "bridge_areas",
            bridge_areas_slot.as_ref(),
            |rows, _params| layers::bridge_areas::render(&ctx, context, rows),
        );
    }

    if zoom >= 16 {
        prefetcher.add(
            "trees",
            None,
            |ctx, conn| async move { layers::trees::query(&ctx, &conn).await }.boxed(),
            |rows, params| layers::trees::render(&ctx, context, rows, params.svg_repo),
        );
    }

    let buildings_slot = if zoom >= 13 {
        prefetcher.shared_query("buildings", |ctx, conn| {
            async move { layers::buildings::query(&ctx, &conn).await }.boxed()
        })
    } else {
        None
    };

    if zoom >= 13 {
        prefetcher.add_shared(
            "buildings",
            "buildings",
            buildings_slot.as_ref(),
            |rows, _params| layers::buildings::render(&ctx, context, rows),
        );
    }

    if zoom >= 12 {
        prefetcher.add_shared(
            "feature_lines_2",
            "feature_lines",
            feature_lines_slot.as_ref(),
            |rows, params| {
                layers::feature_lines::render(
                    &ctx,
                    context,
                    2,
                    rows,
                    params.svg_repo,
                    do_shading.then_some(params.hsd).flatten().map(|datasets| {
                        layers::feature_lines::HillshadingMask {
                            datasets,
                            countries: feature_line_mask_countries,
                        }
                    }),
                )
            },
        );
    }

    if zoom >= 16 {
        prefetcher.add(
            "embankments",
            None,
            |ctx, conn| async move { layers::embankments::query(&ctx, &conn).await }.boxed(),
            |rows, params| layers::embankments::render(&ctx, context, rows, params.svg_repo),
        );
    }

    let ferries_slot = if zoom >= layers::FERRY_MIN_ZOOM {
        prefetcher.shared_query("ferries", |ctx, conn| {
            async move { layers::ferries::query(&ctx, &conn).await }.boxed()
        })
    } else {
        None
    };

    if zoom >= layers::FERRY_MIN_ZOOM {
        prefetcher.add_shared(
            "ferries",
            "ferries",
            ferries_slot.as_ref(),
            |rows, _params| layers::ferries::render(&ctx, context, rows),
        );
    }

    if zoom >= 8 {
        prefetcher.add(
            "roads",
            None,
            |ctx, conn| async move { layers::roads::query(&ctx, &conn).await }.boxed(),
            |rows, _params| layers::roads::render(&ctx, context, rows),
        );
    }

    if zoom >= 14 {
        prefetcher.add(
            "road_access_restrictions",
            None,
            |ctx, conn| {
                async move { layers::road_access_restrictions::query(&ctx, &conn).await }.boxed()
            },
            |rows, params| {
                layers::road_access_restrictions::render(&ctx, context, rows, params.svg_repo)
            },
        );
    }

    if zoom >= 11 {
        prefetcher.add_shared(
            "feature_lines_3",
            "feature_lines",
            feature_lines_slot.as_ref(),
            |rows, params| {
                layers::feature_lines::render(&ctx, context, 3, rows, params.svg_repo, None)
            },
        );
    }

    if do_shading || do_contours {
        use std::sync::Mutex;

        let results: Arc<Mutex<HashMap<Option<&'static str>, Vec<Feature>>>> =
            Arc::new(Mutex::new(HashMap::new()));

        let cutouts: Rc<RefCell<Vec<Geometry>>> = Rc::default();

        // Only what the map draws: a hole where nothing is drawn would show as one.
        for (name, slot, draws) in [
            (
                "bridges_for_shading",
                &bridge_areas_slot,
                zoom >= 15 && to_render.draws(RenderLayer::BridgeAreas),
            ),
            (
                "buildings_for_shading",
                &buildings_slot,
                zoom >= 13 && to_render.draws(RenderLayer::Buildings),
            ),
        ] {
            if !draws {
                continue;
            }

            let cutouts = cutouts.clone();
            let ctx = ctx.clone();

            prefetcher.add_shared(name, name, slot.as_ref(), move |rows, _params| {
                let mut cutouts = cutouts.borrow_mut();

                for row in rows {
                    cutouts.push(row.get_geometry()?.project_to_tile(&ctx.tile_projector));
                }

                Ok(())
            });
        }

        if do_contours
            && zoom >= 12
            && let Some(contour_countries) = shading.contour_countries
        {
            for entry in contour_countries.entries() {
                let acc = results.clone();

                let country = entry.country;

                prefetcher.add(
                    entry.layer_name,
                    Some("contours"),
                    move |ctx, conn| {
                        async move { layers::contours::query(&ctx, &conn, Some(country)).await }
                            .boxed()
                    },
                    move |features, _params| {
                        acc.lock()
                            .expect("mutex not poisoned")
                            .insert(Some(country), features);
                        Ok(())
                    },
                );
            }

            if contour_countries.has_fallback() {
                let acc = results.clone();

                prefetcher.add(
                    "contours_fallback",
                    Some("contours"),
                    |ctx, conn| {
                        async move { layers::contours::query(&ctx, &conn, None).await }.boxed()
                    },
                    move |features, _params| {
                        acc.lock()
                            .expect("mutex not poisoned")
                            .insert(None, features);
                        Ok(())
                    },
                );
            }
        }

        // do_shading || do_contours implies hillshading_hierarchy.is_some() (caller gating).
        let hierarchy = shading
            .hierarchy
            .cloned()
            .expect("do_shading || do_contours implies hierarchy");

        // Only pass contour-countries when the caller actually requested contours.
        let contour_countries_for_render = if do_contours {
            shading.contour_countries.cloned()
        } else {
            None
        };

        let ctx_for_closure = ctx.clone();
        let attribution = attribution.clone();

        prefetcher.push(move |params| {
            let Some(hsd) = params.hsd else { return Ok(()) };

            let dry_land = dry_land.borrow();
            let dry_land = dry_land.as_ref();

            // All sea: everything would be masked away, so don't even load the DEMs.
            if dry_land.is_some_and(|dry_land| !dry_land.has_land()) {
                return Ok(());
            }

            let ctx = &ctx_for_closure;

            let mut results = Arc::try_unwrap(results)
                .expect("all accumulator render_fns already dropped")
                .into_inner()
                .expect("mutex not poisoned");

            let cutouts = cutouts.take();

            let contour_rows: HashMap<Option<&'static str>, Vec<Feature>> =
                contour_countries_for_render
                    .as_ref()
                    .map_or_else(HashMap::new, |cc| {
                        let mut rows: HashMap<Option<&'static str>, Vec<Feature>> = cc
                            .entries()
                            .iter()
                            .map(|e| {
                                (
                                    Some(e.country),
                                    results.remove(&Some(e.country)).unwrap_or_default(),
                                )
                            })
                            .collect();

                        if cc.has_fallback() {
                            rows.insert(None, results.remove(&None).unwrap_or_default());
                        }

                        rows
                    });

            let mut attribution = attribution.borrow_mut();

            let render = || {
                layers::shading_and_contours::render(
                    ctx,
                    context,
                    cutouts,
                    contour_rows,
                    layers::shading_and_contours::ShadingParams {
                        datasets: hsd,
                        hierarchy: &hierarchy,
                        contour_countries: contour_countries_for_render.as_ref(),
                        do_shading,
                        dry_land,
                        attribution: &mut attribution,
                    },
                )
            };

            match dry_land {
                Some(dry_land) => dry_land.masked(ctx, context, render),
                None => render(),
            }
            .with_layer("shading_and_contours")?;

            Ok(())
        });
    }

    if zoom >= 12 {
        prefetcher.add(
            "solar_power_plants",
            None,
            |ctx, conn| async move { layers::solar_power_plants::query(&ctx, &conn).await }.boxed(),
            |rows, _params| layers::solar_power_plants::render(&ctx, context, rows),
        );
    }

    if zoom >= 12 {
        prefetcher.add_shared(
            "feature_lines_4",
            "feature_lines",
            feature_lines_slot.as_ref(),
            |rows, params| {
                layers::feature_lines::render(&ctx, context, 4, rows, params.svg_repo, None)
            },
        );
    }

    if zoom >= 14 {
        prefetcher.add(
            "power_towers_poles",
            None,
            |ctx, conn| async move { layers::power_towers_poles::query(&ctx, &conn).await }.boxed(),
            |rows, _params| layers::power_towers_poles::render(&ctx, context, rows),
        );
    }

    if zoom >= 11 {
        prefetcher.add_shared(
            "winter_sports_boundaries",
            "landcovers",
            landcover_slot.as_ref(),
            |rows, _params| layers::landcover::render_winter_sports_boundaries(&ctx, context, rows),
        );
    }

    if zoom >= 8 {
        prefetcher.add(
            "protected_areas_areas",
            Some("protected_areas"),
            |ctx, conn| {
                async move { layers::protected_areas::query_areas(&ctx, &conn).await }.boxed()
            },
            |rows, _params| layers::protected_areas::render_areas(&ctx, context, rows),
        );
        prefetcher.add(
            "protected_areas_borders",
            Some("protected_areas"),
            |ctx, conn| {
                async move { layers::protected_areas::query_borders(&ctx, &conn).await }.boxed()
            },
            |rows, params| {
                layers::protected_areas::render_borders(&ctx, context, rows, params.svg_repo)
            },
        );
    }

    if zoom >= 13 {
        prefetcher.add(
            "special_parks",
            None,
            |ctx, conn| async move { layers::special_parks::query(&ctx, &conn).await }.boxed(),
            |rows, _params| layers::special_parks::render(&ctx, context, rows),
        );
    }

    if zoom >= 10 {
        prefetcher.add(
            "military_areas",
            None,
            |ctx, conn| async move { layers::military_areas::query(&ctx, &conn).await }.boxed(),
            |rows, _params| layers::military_areas::render(&ctx, context, rows),
        );
    }

    if zoom >= 8 {
        prefetcher.add(
            "borders",
            Some("country_borders"),
            |ctx, conn| async move { layers::borders::query(&ctx, &conn).await }.boxed(),
            |rows, _params| layers::borders::render(&ctx, context, rows),
        );
    }

    {
        let min_zoom = if to_render.draws(RenderLayer::RoutesHikingKst) {
            8
        } else {
            9
        };

        if zoom >= min_zoom {
            let to_render = to_render.clone();
            let to_render1 = to_render.clone();

            prefetcher.add(
                "routes_marking",
                Some("routes"),
                |ctx, conn| {
                    async move { layers::routes::query_marking(&ctx, &conn, &to_render).await }
                        .boxed()
                },
                |rows, params| {
                    layers::routes::render_marking(&ctx, context, rows, to_render1, params.svg_repo)
                },
            );
        }
    }

    if zoom >= 14 {
        prefetcher.add_shared(
            "feature_lines_5",
            "feature_lines",
            feature_lines_slot.as_ref(),
            |rows, params| {
                layers::feature_lines::render(&ctx, context, 5, rows, params.svg_repo, None)
            },
        );
    }

    if let Some(CustomLayer {
        features,
        order: CustomLayerOrder::Natural,
        glow_color,
        ..
    }) = &request.custom_layer
    {
        if let Some(glow) = glow_color {
            let color = (
                glow.color.r(),
                glow.color.g(),
                glow.color.b(),
                glow.color.a(),
            );
            let glow_width = glow.width;
            let ctx = ctx.clone();
            prefetcher.push(move |_params| {
                layers::custom::render_glow(&ctx, context, features, color, glow_width)
                    .with_layer("custom_glow")
            });
        }

        prefetcher.push(|_params| {
            layers::custom::render_lines_polygons(&ctx, context, features)
                .with_layer("custom_lines_polygons")
        });
    }

    if zoom >= 14 {
        prefetcher.add(
            "fixmes_points",
            Some("fixmes"),
            |ctx, conn| async move { layers::fixmes::query_points(&ctx, &conn).await }.boxed(),
            |rows, params| layers::fixmes::render_points(&ctx, context, rows, params.svg_repo),
        );
        prefetcher.add(
            "fixmes_line",
            None,
            |ctx, conn| async move { layers::fixmes::query_lines(&ctx, &conn).await }.boxed(),
            |rows, params| layers::fixmes::render_lines(&ctx, context, rows, params.svg_repo),
        );
    }

    // The group has to follow the same gate as the stages inside it: `push` has no
    // name, so nothing else would stop an overlay compositing an empty group.
    if zoom >= 13 && key_enabled(&request.layers, "valleys", "valleys_ridges") {
        let opacity = 0.5 - (zoom as f64 - 13.0) / 10.0;

        prefetcher.push(|_params| {
            context.push_group();
            Ok(())
        });

        prefetcher.add(
            "valleys",
            Some("valleys_ridges"),
            |ctx, conn| {
                async move { layers::valleys_ridges::query_valleys(&ctx, &conn).await }.boxed()
            },
            |rows, _params| layers::valleys_ridges::render_valleys(&ctx, context, rows),
        );

        prefetcher.add(
            "ridges",
            Some("valleys_ridges"),
            |ctx, conn| {
                async move { layers::valleys_ridges::query_ridges(&ctx, &conn).await }.boxed()
            },
            |rows, _params| layers::valleys_ridges::render_ridges(&ctx, context, rows),
        );

        prefetcher.push(move |_params| {
            context.pop_group_to_source()?;
            context.paint_with_alpha(opacity)?;
            Ok(())
        });
    }

    if let Some(CustomLayer {
        features,
        order: CustomLayerOrder::Natural,
        label_style,
        ..
    }) = &request.custom_layer
    {
        let label_style = *label_style;

        {
            let ctx = ctx.clone();
            prefetcher.push(move |params| {
                layers::custom::render_points(&ctx, context, features, params.collision)
                    .with_layer("custom_points")
            });
        }

        {
            let ctx = ctx.clone();
            prefetcher.push(move |params| {
                layers::custom::render_line_polygon_labels(
                    &ctx,
                    context,
                    features,
                    params.collision,
                    label_style,
                )
                .with_layer("custom_line_polygon_labels")
            });
        }

        {
            let ctx = ctx.clone();
            prefetcher.push(move |params| {
                layers::custom::render_point_labels(
                    &ctx,
                    context,
                    features,
                    params.collision,
                    label_style,
                )
                .with_layer("custom_point_labels")
            });
        }
    }

    if (8..=14).contains(&zoom) {
        prefetcher.add(
            "place_names",
            None,
            |ctx, conn| async move { layers::place_names::query(&ctx, &conn).await }.boxed(),
            |rows, params| {
                layers::place_names::render(&ctx, context, rows, &mut Some(params.collision))
            },
        );
    }

    if (8..=10).contains(&zoom) {
        prefetcher.add(
            "national_park_names",
            None,
            |ctx, conn| {
                async move { layers::national_park_names::query(&ctx, &conn).await }.boxed()
            },
            |rows, params| {
                layers::national_park_names::render(&ctx, context, rows, params.collision)
            },
        );
    }

    if (13..=16).contains(&zoom) {
        prefetcher.add(
            "special_park_names",
            None,
            |ctx, conn| async move { layers::special_park_names::query(&ctx, &conn).await }.boxed(),
            |rows, params| {
                layers::special_park_names::render(&ctx, context, rows, params.collision)
            },
        );
    }

    let pois_to_label_slot: Rc<RefCell<Option<layers::pois::ToLabel>>> =
        Rc::new(RefCell::new(None));

    if zoom >= 10 {
        let kst = to_render.draws(RenderLayer::RoutesHikingKst);
        let slot_icons = pois_to_label_slot.clone();
        let ctx = ctx.clone();

        prefetcher.add(
            "poi_icons",
            Some("pois"),
            move |ctx, conn| async move { layers::pois::query(&ctx, &conn, kst).await }.boxed(),
            move |rows, params| {
                let to_label = layers::pois::render_icons(
                    &ctx,
                    context,
                    rows,
                    params.collision,
                    params.svg_repo,
                )?;

                *slot_icons.borrow_mut() = Some(to_label);

                Ok(())
            },
        );
    }

    if zoom >= 10 {
        let slot_labels = pois_to_label_slot;
        let ctx = ctx.clone();

        prefetcher.push(move |params| {
            let to_label = slot_labels.borrow_mut().take().unwrap_or_default();
            layers::pois::render_labels(&ctx, context, to_label, params.collision)
                .with_layer("poi_labels")
        });
    }

    if zoom >= 10 {
        prefetcher.add(
            "water_area_names",
            Some("water_areas"),
            |ctx, conn| async move { layers::water_area_names::query(&ctx, &conn).await }.boxed(),
            |rows, params| layers::water_area_names::render(&ctx, context, rows, params.collision),
        );
    }

    // with the shops and offices: most are companies, apartment blocks or parts of
    // grounds that carry the name already
    if zoom >= 20 {
        prefetcher.add(
            "building_names",
            None,
            |ctx, conn| async move { layers::building_names::query(&ctx, &conn).await }.boxed(),
            |rows, params| layers::building_names::render(&ctx, context, rows, params.collision),
        );
    }

    if zoom >= 12 {
        prefetcher.add(
            "bordered_area_names_centroids",
            Some("protected_areas"),
            |ctx, conn| {
                async move { layers::bordered_area_names::query_centroids(&ctx, &conn).await }
                    .boxed()
            },
            |rows, params| {
                layers::bordered_area_names::render_centroids(&ctx, context, rows, params.collision)
            },
        );
        prefetcher.add(
            "bordered_area_names_borders",
            Some("protected_areas"),
            |ctx, conn| {
                async move { layers::bordered_area_names::query_borders(&ctx, &conn).await }.boxed()
            },
            |rows, params| {
                layers::bordered_area_names::render_borders(&ctx, context, rows, params.collision)
            },
        );
        prefetcher.add(
            "landcover_names",
            Some("landcovers"),
            |ctx, conn| async move { layers::landcover_names::query(&ctx, &conn).await }.boxed(),
            |rows, params| layers::landcover_names::render(&ctx, context, rows, params.collision),
        );
    }

    if zoom >= 15 {
        prefetcher.add(
            "locality_names",
            None,
            |ctx, conn| async move { layers::locality_names::query(&ctx, &conn).await }.boxed(),
            |rows, params| layers::locality_names::render(&ctx, context, rows, params.collision),
        );
    }

    if zoom >= 18 {
        prefetcher.add(
            "housenumbers",
            None,
            |ctx, conn| async move { layers::housenumbers::query(&ctx, &conn).await }.boxed(),
            |rows, params| layers::housenumbers::render(&ctx, context, rows, params.collision),
        );
    }

    if zoom >= 15 {
        prefetcher.add(
            "highway_names",
            Some("roads"),
            |ctx, conn| async move { layers::highway_names::query(&ctx, &conn).await }.boxed(),
            |rows, params| layers::highway_names::render(&ctx, context, rows, params.collision),
        );
    }

    if zoom >= 14 {
        let render_clone = to_render.clone();
        prefetcher.add(
            "routes_labels",
            Some("routes"),
            move |ctx, conn| {
                async move { layers::routes::query_labels(&ctx, &conn, &render_clone).await }
                    .boxed()
            },
            |rows, params| {
                layers::routes::render_labels(
                    &ctx,
                    context,
                    rows,
                    params.collision,
                    params.svg_repo,
                )
            },
        );
    }

    if zoom >= layers::FERRY_NAMES_MIN_ZOOM {
        prefetcher.add_shared(
            "ferry_names",
            "ferries",
            ferries_slot.as_ref(),
            |rows, params| layers::ferries::render_names(&ctx, context, rows, params.collision),
        );
    }

    if zoom >= 16 {
        prefetcher.add(
            "aerialway_names",
            Some("feature_lines"),
            |ctx, conn| async move { layers::aerialway_names::query(&ctx, &conn).await }.boxed(),
            |rows, params| layers::aerialway_names::render(&ctx, context, rows, params.collision),
        );
    }

    if zoom >= 16 {
        prefetcher.add(
            "golf_hole_refs",
            Some("feature_lines"),
            |ctx, conn| async move { layers::golf_hole_refs::query(&ctx, &conn).await }.boxed(),
            |rows, params| layers::golf_hole_refs::render(&ctx, context, rows, params.collision),
        );
    }

    if zoom >= 12 {
        prefetcher.add(
            "water_line_names",
            Some("water_lines"),
            |ctx, conn| async move { layers::water_line_names::query(&ctx, &conn).await }.boxed(),
            |rows, params| layers::water_line_names::render(&ctx, context, rows, params.collision),
        );
    }

    if (15..=17).contains(&zoom) {
        prefetcher.add(
            "place_names_highzoom",
            Some("place_names"),
            |ctx, conn| async move { layers::place_names::query(&ctx, &conn).await }.boxed(),
            |rows, params| {
                layers::place_names::render(&ctx, context, rows, &mut Some(params.collision))
            },
        );
    }

    if zoom < 8 && to_render.draws(RenderLayer::CountryNames) {
        let rect = ctx.bbox.project_to_tile(&ctx.tile_projector);

        prefetcher.push(move |_params| {
            context.save()?;
            context.rectangle(rect.min().x, rect.min().y, rect.width(), rect.height());
            context.set_source_color_a(colors::WHITE, 0.33);
            context.fill()?;
            context.restore()?;

            Ok(())
        });

        prefetcher.add(
            "country_borders",
            None,
            |ctx, conn| async move { layers::borders::query(&ctx, &conn).await }.boxed(),
            |rows, _params| layers::borders::render(&ctx, context, rows),
        );

        prefetcher.add(
            "country_names",
            None,
            |ctx, conn| async move { layers::country_names::query(&ctx, &conn).await }.boxed(),
            |rows, _params| layers::country_names::render(&ctx, context, rows),
        );
    }

    // Above the other labels, country names included: the names are translucent and widely
    // spaced, so labels under them stay readable, while below them they would be hidden by
    // those labels' halos.
    if (5..=11).contains(&zoom) {
        prefetcher.add(
            "geonames",
            None,
            |ctx, conn| async move { layers::geonames::query(&ctx, &conn).await }.boxed(),
            |rows, _params| layers::geonames::render(&ctx, context, rows),
        );
    }

    // Icons and their labels in one stage: on an overlay there are no other POIs
    // for them to interleave with, so they only have to miss each other.
    if zoom >= layers::pois::WAYMARKING_MIN_ZOOM {
        let kst = to_render.draws(RenderLayer::RoutesHikingKst);
        let selection = to_render.clone();
        let ctx = ctx.clone();

        prefetcher.add(
            "waymarking",
            None,
            move |ctx, conn| {
                async move { layers::pois::query_waymarking(&ctx, &conn, kst, &selection).await }
                    .boxed()
            },
            move |rows, params| {
                let to_label = layers::pois::render_icons(
                    &ctx,
                    context,
                    rows,
                    params.collision,
                    params.svg_repo,
                )?;

                layers::pois::render_labels(&ctx, context, to_label, params.collision)
            },
        );
    }

    // Last of the map layers: a grade qualifies everything drawn below it, and as
    // an overlay it has nothing of its own to hide behind.
    //
    // Every grade reads a column that only exists after an `osm_roads` reimport,
    // and a missing column fails the whole render rather than drawing nothing —
    // so a variant naming one must not be deployed ahead of the import.
    //
    // One query each. If a variant ever wants several at once, `shared_query` is
    // the mechanism — but every variant today carries exactly one, where sharing
    // would be a pessimisation.
    if zoom >= graded_dots::MIN_ZOOM {
        for (layer, name, dots) in graded_dots::ALL {
            if !to_render.draws(layer) {
                continue;
            }

            let ctx = ctx.clone();

            prefetcher.add(
                name,
                None,
                move |c, conn| async move { graded_dots::query(dots, &c, &conn).await }.boxed(),
                move |rows, _params| graded_dots::render(dots, &ctx, context, rows),
            );
        }
    }

    if let Some(coverage_geometry) = coverage_geometry {
        prefetcher.push(|_params| {
            layers::blur_edges::render(&ctx, context, coverage_geometry)
                .with_layer("blur_edges")?;

            context.pop_group_to_source()?;
            context.paint()?;

            Ok(())
        });
    }

    if let Some(CustomLayer {
        features,
        order: CustomLayerOrder::Topmost,
        glow_color,
        label_style,
        ..
    }) = &request.custom_layer
    {
        let label_style = *label_style;

        if let Some(glow) = glow_color {
            let color = (
                glow.color.r(),
                glow.color.g(),
                glow.color.b(),
                glow.color.a(),
            );
            let glow_width = glow.width;
            let ctx = ctx.clone();
            prefetcher.push(move |_params| {
                layers::custom::render_glow(&ctx, context, features, color, glow_width)
                    .with_layer("custom_glow")
            });
        }

        prefetcher.push(|_params| {
            layers::custom::render_lines_polygons(&ctx, context, features)
                .with_layer("custom_lines_polygons")
        });

        {
            let ctx = ctx.clone();
            prefetcher.push(move |_params| {
                // Topmost custom markers/labels sit above all lower layers, so
                // they collide only among themselves: a private collision set
                // (not the shared `params.collision`) means labels avoid the
                // custom markers and each other while ignoring everything below.
                let mut collision = Collision::new(Some(context));

                layers::custom::render_points(&ctx, context, features, &mut collision)
                    .with_layer("custom_points")?;

                layers::custom::render_line_polygon_labels(
                    &ctx,
                    context,
                    features,
                    &mut collision,
                    label_style,
                )
                .with_layer("custom_line_polygon_labels")?;

                layers::custom::render_point_labels(
                    &ctx,
                    context,
                    features,
                    &mut collision,
                    label_style,
                )
                .with_layer("custom_point_labels")?;

                Ok(())
            });
        }
    }

    let collision = &mut Collision::new(Some(context));

    prefetcher.run(context, svg_repo, shading.datasets, collision, presence)?;

    let mut attribution = Rc::try_unwrap(attribution)
        .expect("all layer render_fns already dropped")
        .into_inner();

    // Every vector layer is OSM-derived, so a map render always credits it; a legend
    // render draws no map data at all.
    if ctx.legend.is_none() {
        attribution.add_osm();
    }

    // Decorations (scale bar, north arrow, attribution) are drawn last so they
    // sit on top of everything, and never on legend renders. The attribution
    // names the datasets above, so it has to follow them.
    if ctx.legend.is_none()
        && let Some(decorations) = &request.decorations
    {
        layers::decorations::render(&ctx, context, decorations, &attribution)?;
    }

    if let Some(hillshading_datasets) = shading.datasets {
        hillshading_datasets.evict_unused();
    }

    Ok(attribution)
}
