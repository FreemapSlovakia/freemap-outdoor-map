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
            geometry FROM osm_power_generators
        WHERE
            source = 'solar' AND
            geometry && ST_MakeEnvelope($1, $2, $3, $4, 3857)
        ORDER BY
            osm_id
    ";

    client
        .query(sql, &ctx.bbox_query_params(None).as_params())
        .await
}

pub fn render(ctx: &Ctx, context: &Context, rows: Vec<Feature>) -> LayerRenderResult {
    let _span = tracy_client::span!("solar_power_plants::render");

    let zoom = ctx.zoom;

    let tile_projector = &ctx.tile_projector;

    let d = zoom_spacing(zoom);

    for row in rows {
        let geom = row.get_geometry()?;

        context.push_group();

        let projected = geom.project_to_tile(tile_projector);

        path_geometry(context, &projected);

        let path = context.copy_path()?;

        context.save()?;

        context.clip();

        context.set_source_color(colors::SOLAR_BG);
        context.paint()?;

        context.set_source_color(colors::SOLAR_FG);
        context.set_dash(&[], 0.0);
        context.set_line_width(1.0);

        hatch_geometry(context, &geom, tile_projector, zoom, d, 0.0)?;
        hatch_geometry(context, &geom, tile_projector, zoom, d, 90.0)?;

        context.stroke()?;

        // The border is clipped to the outline instead of using `Atop`, which Cairo's PDF
        // backend rasterizes; over the opaque fill the two are equivalent.
        context.append_path(&path);
        context.set_source_color(colors::SOLAR_PLANT_BORDER);
        context.set_dash(&[], 0.0);
        context.set_line_width(2.0);
        context.stroke()?;

        context.restore()?;

        context.pop_group_to_source()?;
        context.paint()?;
    }

    Ok(())
}
