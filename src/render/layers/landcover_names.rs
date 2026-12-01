use crate::render::{
    Feature,
    collision::Collision,
    colors,
    ctx::Ctx,
    draw::{
        font_options::FontAndLayoutOptions,
        text::{TextOptions, draw_text},
    },
    feature::{GEOMETRY_COLUMN, WrongTypeError},
    layer_render_error::LayerRenderResult,
    projectable::TileProjectable,
    regex_replacer::{Replacement, replace},
};
use cairo::Context;
use cosmic_text::Style;
use geo::{Centroid, Geometry};
use regex::Regex;
use std::sync::LazyLock;

static REPLACEMENTS: LazyLock<Vec<Replacement>> = LazyLock::new(|| {
    vec![
        (
            Regex::new("[Čč]istička odpadových vôd").expect("regex"),
            "ČOV",
        ),
        (
            Regex::new("[Pp]oľnohospodárske družstvo").expect("regex"),
            "PD",
        ),
        (Regex::new("[Nn]ámestie").expect("regex"), "nám. "),
    ]
});

/// Smallest area, in ground m², whose name is drawn at `zoom`.
pub fn min_label_area(zoom: u8) -> f32 {
    2_400_000.0f32 / (2.0f32 * (zoom as f32 - 10.0)).exp2()
}

pub async fn query(
    ctx: &Ctx,
    client: &tokio_postgres::Client,
) -> Result<Vec<tokio_postgres::Row>, tokio_postgres::Error> {
    // TODO include types (`type IN`), don't exclude (`type NOT IN`)
    // TODO ... or maybe merge with bordered_area_names
    // nested sql is to remove duplicate entries imported by imposm because we use `mappings` in yaml
    let sql = format!(
        "
        WITH main AS (
            SELECT DISTINCT ON (osm_id)
                geometry,
                {},
                type,
                area,
                osm_id AS osm_id
            FROM
                osm_landcovers
            WHERE
                type NOT IN ('zoo', 'theme_park', 'resort', 'winter_sports', 'national_park',
                    'protected_area', 'nature_reserve', 'aquaculture', 'pier') AND
                -- golf course parts are named by their hole number, which the hole line
                -- shows; a part also tagged landuse=grass comes as a grass row too
                osm_id NOT IN (
                    SELECT osm_id FROM osm_landcovers
                    WHERE
                        type IN ('golf_bunker', 'golf_fairway', 'golf_green', 'golf_rough', 'golf_tee') AND
                        geometry && ST_Expand(ST_MakeEnvelope($1, $2, $3, $4, 3857), $5)
                ) AND
                area >= $6 AND
                (name <> '' OR tags ? 'ref') AND
                geometry && ST_Expand(ST_MakeEnvelope($1, $2, $3, $4, 3857), $5)
        )
        SELECT
            name,
            type,
            ST_PointOnSurface(geometry) AS geometry
        FROM
            main
        WHERE
            name <> ''
        ORDER BY
            area DESC,
            osm_id
    ",
        if ctx.zoom < 15 {
            "name"
        } else {
            "CASE WHEN type IN ('forest', 'forest_compartment') AND tags ? 'ref' THEN CASE WHEN name = '' THEN tags->'ref' ELSE tags->'ref' || ', ' || name END ELSE name END AS name"
        }
    );

    client
        .query(
            &sql,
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
    let _span = tracy_client::span!("landcover_names::render");

    let mut text_options = TextOptions {
        flo: FontAndLayoutOptions {
            style: Style::Italic,
            ..FontAndLayoutOptions::default()
        },
        color: colors::PROTECTED,
        ..TextOptions::default()
    };

    for row in rows {
        let typ = row.get_string("type")?;

        let natural = matches!(
            typ,
            "forest"
                | "wood"
                | "tree_group"
                | "scrub"
                | "heath"
                | "grassland"
                | "scree"
                | "blockfield"
                | "meadow"
                | "fell"
                | "wetland"
        );

        text_options.flo.style = if natural {
            Style::Italic
        } else {
            Style::Normal
        };

        text_options.color = if natural {
            colors::PROTECTED
        } else {
            colors::AREA_LABEL
        };

        let g = match row.get_geometry()? {
            Geometry::Point(point) => point,
            Geometry::Polygon(polygon) => polygon.centroid().expect("centroid"),
            Geometry::MultiPolygon(mp) => mp.centroid().expect("centroid"),
            _ => {
                return Err(
                    crate::render::layer_render_error::LayerRenderError::FeatureError(
                        crate::render::FeatureError::WrongTypeError(WrongTypeError::new(
                            GEOMETRY_COLUMN,
                            "Point, Polygon or Multipolygon",
                            "?",
                        )),
                    ),
                );
            }
        };

        draw_text(
            context,
            Some(collision),
            &g.project_to_tile(&ctx.tile_projector),
            &replace(row.get_string("name")?, &REPLACEMENTS),
            &text_options,
        )?;
    }

    Ok(())
}
