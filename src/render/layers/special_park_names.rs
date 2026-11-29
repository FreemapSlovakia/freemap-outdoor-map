use crate::render::{
    Feature,
    collision::Collision,
    colors,
    ctx::Ctx,
    draw::{
        font_options::FontAndLayoutOptions,
        text::{TextOptions, draw_text},
    },
    layer_render_error::LayerRenderResult,
    layers::landcover_names::min_label_area,
    projectable::TileProjectable,
};
use cairo::Context;
use cosmic_text::Style;

pub async fn query(
    ctx: &Ctx,
    client: &tokio_postgres::Client,
) -> Result<Vec<tokio_postgres::Row>, tokio_postgres::Error> {
    let sql = "
        SELECT
            name,
            geometry
        FROM
            osm_pois
        WHERE
            name <> '' AND
            type IN ('zoo', 'theme_park', 'resort') AND
            -- a point has no area; nothing else draws it
            (area >= $6 OR area = 0) AND
            geometry && ST_Expand(ST_MakeEnvelope($1, $2, $3, $4, 3857), $5)
        ORDER BY
            osm_id
    ";

    client
        .query(
            sql,
            &ctx.bbox_query_params(Some(512.0))
                .push(min_label_area(ctx.zoom))
                .as_params(),
        )
        .await
}

pub fn render(
    ctx: &Ctx,
    context: &Context,
    rows: Vec<Feature>,
    collision: &mut Collision,
) -> LayerRenderResult {
    let _span = tracy_client::span!("special_park_names::render");

    // TODO maybe move to landcover_names.rs

    let text_options = TextOptions {
        flo: FontAndLayoutOptions {
            style: Style::Normal,
            size: 11.0 + (ctx.zoom as f64).mul_add(0.75, -10.0).exp2(),
            ..FontAndLayoutOptions::default()
        },
        color: colors::SPECIAL_PARK,
        ..TextOptions::default()
    };

    for row in rows {
        draw_text(
            context,
            Some(collision),
            &row.get_point()?.project_to_tile(&ctx.tile_projector),
            row.get_string("name")?,
            &text_options,
        )?;
    }

    Ok(())
}
