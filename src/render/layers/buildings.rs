use crate::render::{
    Feature,
    colors::{self, ContextExt},
    ctx::Ctx,
    draw::{
        hatch::{hatch_geometry, zoom_spacing},
        path_geom::path_geometry,
    },
    layer_render_error::LayerRenderResult,
    projectable::TileProjectable,
};
use cairo::Context;

pub async fn query(
    ctx: &Ctx,
    client: &tokio_postgres::Client,
) -> Result<Vec<tokio_postgres::Row>, tokio_postgres::Error> {
    let sql = "
        SELECT
            type,
            geometry
        FROM
            osm_buildings
        WHERE
            geometry && ST_MakeEnvelope($1, $2, $3, $4, 3857)
    ";

    client
        .query(sql, &ctx.bbox_query_params(None).as_params())
        .await
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Lifecycle {
    Construction,
    Disused,
    Abandoned,
    Ruins,
}

/// The lifecycle a building of `typ` is drawn in, or `None` for one in use.
pub fn lifecycle(typ: &str) -> Option<Lifecycle> {
    [
        ("construction", Lifecycle::Construction),
        ("disused", Lifecycle::Disused),
        ("abandoned", Lifecycle::Abandoned),
        ("ruins", Lifecycle::Ruins),
    ]
    .into_iter()
    .find(|(prefix, _)| {
        typ == *prefix
            || typ
                .strip_prefix(prefix)
                .is_some_and(|rest| rest.starts_with(':'))
    })
    .map(|(_, lifecycle)| lifecycle)
}

pub fn render(ctx: &Ctx, context: &Context, rows: &[Feature]) -> LayerRenderResult {
    let _span = tracy_client::span!("buildings::render");

    context.save()?;

    for row in rows {
        let unprojected = row.get_geometry()?;
        let geom = unprojected.project_to_tile(&ctx.tile_projector);

        path_geometry(context, &geom);

        match lifecycle(row.get_string("type")?) {
            Some(Lifecycle::Construction) => {
                draw_construction(ctx, context, &unprojected, &geom)?;
                draw_dashed(context, None)?;
            }
            Some(Lifecycle::Disused) => draw_dashed(context, Some(0.66))?,
            Some(Lifecycle::Abandoned) => draw_dashed(context, Some(0.33))?,
            Some(Lifecycle::Ruins) => draw_dashed(context, None)?,
            None => {
                context.set_source_color(colors::BUILDING);
                context.fill()?;
            }
        }
    }

    context.restore()?;

    Ok(())
}

/// Diagonal stripes of a construction-site board.
fn draw_construction(
    ctx: &Ctx,
    context: &Context,
    unprojected: &geo::Geometry,
    projected: &geo::Geometry,
) -> Result<(), cairo::Error> {
    context.save()?;
    context.clip_preserve();

    context.set_source_color(colors::BUILDING_CONSTRUCTION);
    context.fill()?;

    let spacing = zoom_spacing(ctx.zoom);

    context.set_dash(&[], 0.0);
    context.set_line_width(spacing / 2.0);
    context.set_source_color(colors::BUILDING_CONSTRUCTION_STRIPE);
    hatch_geometry(
        context,
        unprojected,
        &ctx.tile_projector,
        ctx.zoom,
        spacing,
        -45.0,
    )?;
    context.stroke()?;

    context.restore()?;

    // Restore the outline for the dashed stroke that follows.
    path_geometry(context, projected);

    Ok(())
}

/// A translucent fill and dashed outline, kept inside the outline by a clip. A
/// `DestIn` group would do the same, but the PDF backend rasterizes the whole
/// page for it.
fn draw_dashed(context: &Context, fill_alpha: Option<f64>) -> Result<(), cairo::Error> {
    context.save()?;
    context.clip_preserve();

    if let Some(alpha) = fill_alpha {
        context.set_source_color_a(colors::BUILDING, alpha);
        context.fill_preserve()?;
    }

    context.set_dash(&[3.0, 3.0], 0.0);
    context.set_line_width(2.0);
    context.set_source_color(colors::BUILDING);
    context.stroke()?;

    context.restore()
}
