use crate::render::{
    attribution::{Attribution, FALLBACK_KEY, OSM as OSM_CODE},
    colors::{self, ContextExt},
    ctx::Ctx,
    draw::{
        font_options::FontAndLayoutOptions,
        text::{TextOptions, draw_text, measure_line},
    },
    render_request::{AttributionDecoration, Decorations, Logo},
};
use cairo::{
    Content, Context, Format, ImageSurface, LineCap, LineJoin, RecordingSurface, Rectangle,
};
use geo::Point;
use gio::glib;
use image::{GrayImage, imageops};

/// Inset (in logical pixels) of every decoration from the image edges.
const MARGIN: f64 = 12.0;

/// White outline every decoration gets, reaching this far past its ink.
const HALO: f64 = 2.0;
const HALO_OPACITY: f64 = 0.9;

/// Draw the requested cartographic decorations on top of the finished map.
///
/// All coordinates are in logical (CSS) pixels: the caller's Cairo context is
/// already scaled by the request's `scale`, and `ctx.size` is the logical size,
/// so the bottom-right corner is `(ctx.size.width, ctx.size.height)`.
pub fn render(
    ctx: &Ctx,
    context: &Context,
    decorations: &Decorations,
    attribution: &Attribution,
) -> cairo::Result<()> {
    let scale_bar_right = if decorations.scale_bar {
        with_shadow(ctx, context, |c| {
            draw_scale_bar(ctx, c, decorations.center_lat)
        })?
    } else {
        0.0
    };

    if let Some(label) = &decorations.north_arrow {
        with_shadow(ctx, context, |c| draw_north_arrow(ctx, c, label))?;
    }

    if let Some(logo) = decorations.logo {
        with_shadow(ctx, context, |c| draw_logo(c, logo))?;
    }

    if let Some(decoration) = &decorations.attribution {
        let credits = compose_attribution(decoration, attribution);

        if !credits.is_empty() {
            with_shadow(ctx, context, |c| {
                draw_attribution(ctx, c, &credits, scale_bar_right)
            })?;
        }
    }

    Ok(())
}

/// The drop shadow under every decoration, lifting it off the map where its
/// white halo blends into a light background.
const SHADOW_OPACITY: f64 = 0.5;
const SHADOW_SIGMA: f64 = 0.8;
const SHADOW_OFFSET: f64 = 0.6;
const MAX_SHADOW_SCALE: f64 = 4.0;

/// Runs `draw` twice: into a recording, whose blurred silhouette is masked onto
/// `context` as the shadow, then onto `context` itself. Only the decoration's
/// own extents are rasterized, and on a vector surface the shadow lands as an
/// image under vector decorations.
fn with_shadow<T>(
    ctx: &Ctx,
    context: &Context,
    draw: impl Fn(&Context) -> cairo::Result<T>,
) -> cairo::Result<T> {
    let recording = RecordingSurface::create(Content::ColorAlpha, None)?;

    draw(&Context::new(&recording)?)?;

    let (x, y, w, h) = recording.ink_extents();

    if w > 0.0 && h > 0.0 {
        paint_shadow(ctx.scale, context, &recording, Rectangle::new(x, y, w, h))?;
    }

    draw(context)
}

fn paint_shadow(
    scale: f64,
    context: &Context,
    recording: &RecordingSurface,
    ink: Rectangle,
) -> cairo::Result<()> {
    // Room for the blur to fade out on every side.
    let pad = (SHADOW_SIGMA * 3.0).ceil();

    let left = ink.x() - pad;
    let top = ink.y() - pad;

    let (logical_w, logical_h) = (
        2.0f64.mul_add(pad, ink.width()),
        2.0f64.mul_add(pad, ink.height()),
    );

    // A blur gains nothing from print resolution, and cairo refuses an image
    // side past 32767 px, which a credit line at a large scale would reach.
    let scale = scale
        .min(MAX_SHADOW_SCALE)
        .min(32767.0 / logical_w.max(logical_h));

    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "kept under cairo's image limit above"
    )]
    let (w, h) = (
        (logical_w * scale).floor() as u32,
        (logical_h * scale).floor() as u32,
    );

    if w == 0 || h == 0 {
        return Ok(());
    }

    let to_i32 = |v: u32| i32::try_from(v).map_err(|_| cairo::Error::InvalidSize);

    let mut silhouette = ImageSurface::create(Format::A8, to_i32(w)?, to_i32(h)?)?;

    {
        let c = Context::new(&silhouette)?;
        c.scale(scale, scale);
        c.set_source_surface(recording, -left, -top)?;
        c.paint()?;
    }

    #[expect(clippy::cast_sign_loss, reason = "a stride is positive")]
    let stride = silhouette.stride() as usize;

    let alpha: Vec<u8> = {
        let data = silhouette
            .data()
            .map_err(|_| cairo::Error::SurfaceFinished)?;

        data.chunks(stride)
            .take(h as usize)
            .flat_map(|row| row[..w as usize].iter().copied())
            .collect()
    };

    let gray = GrayImage::from_vec(w, h, alpha).ok_or(cairo::Error::InvalidSize)?;

    #[expect(clippy::cast_possible_truncation, reason = "a blur radius")]
    let blurred = imageops::blur(&gray, (SHADOW_SIGMA * scale) as f32).into_raw();

    let mut shadow = ImageSurface::create(Format::A8, to_i32(w)?, to_i32(h)?)?;

    {
        #[expect(clippy::cast_sign_loss, reason = "a stride is positive")]
        let stride = shadow.stride() as usize;

        let mut data = shadow.data().map_err(|_| cairo::Error::SurfaceFinished)?;

        for (row, src) in data.chunks_mut(stride).zip(blurred.chunks(w as usize)) {
            row[..w as usize].copy_from_slice(src);
        }
    }

    context.save()?;
    context.translate(left + SHADOW_OFFSET, top + SHADOW_OFFSET);
    context.scale(1.0 / scale, 1.0 / scale);
    context.set_source_color_a(colors::BLACK, SHADOW_OPACITY);
    context.mask_surface(&shadow, 0.0, 0.0)?;
    context.restore()?;

    Ok(())
}

/// Where a code sits in the credit line: what every render draws from, then the
/// datasets that answered for somewhere, then the global models that filled what
/// those did not cover. Mirrors the order the web client shows.
fn rank(code: &str) -> u8 {
    if code == OSM_CODE {
        0
    } else if code.ends_with(&format!(":{FALLBACK_KEY}")) {
        2
    } else {
        1
    }
}

/// Code the renderer's own credit is addressed by. Not a dataset — this is the
/// map being drawn — but it takes a `titles` override like one, so a portal
/// serving this map under its own name can say so.
const MAP_CODE: &str = "map";

/// What that credit says when the caller offers nothing.
const FREEMAP: &str = "©\u{a0}Freemap Slovakia";

/// The credits for one render: this map, then the caller's own — whatever it
/// drew that the renderer cannot know — then the datasets that contributed a
/// pixel. A title is named once however many codes carry it, under the
/// strongest claim it has.
fn compose_attribution(
    decoration: &AttributionDecoration,
    attribution: &Attribution,
) -> Vec<String> {
    let mut ranked: Vec<(u8, &str)> = Vec::new();

    for code in attribution.codes() {
        let Some(catalog) = decoration.catalog.get(code) else {
            continue;
        };

        // Only OpenStreetMap's credit is a phrase to translate. Every other
        // title is a rights-holder's own name, and a code can carry several of
        // them — Belgium's relief is two regional models — which one
        // replacement string cannot stand in for without dropping the rest.
        let titles: Vec<&str> = match decoration.overrides.get(code) {
            Some(title) if code == OSM_CODE => vec![title.as_str()],
            _ => catalog.iter().map(String::as_str).collect(),
        };

        for title in titles {
            match ranked.iter_mut().find(|(_, held)| *held == title) {
                Some(held) => held.0 = held.0.min(rank(code)),
                None => ranked.push((rank(code), title)),
            }
        }
    }

    // Its codes are another server's, so they arrive as titles, ranked as a
    // region's own dataset.
    for title in &decoration.background {
        if !ranked.iter().any(|(_, held)| held == title) {
            ranked.push((1, title));
        }
    }

    ranked.sort_by_cached_key(|(rank, title)| (*rank, collation_key(title)));

    let mut credits = vec![
        decoration
            .overrides
            .get(MAP_CODE)
            .map_or(FREEMAP, String::as_str)
            .to_owned(),
    ];

    credits.extend(decoration.extra.iter().cloned());

    for (_, title) in ranked {
        if !credits.iter().any(|credit| credit == title) {
            credits.push(title.to_owned());
        }
    }

    credits
}

/// Approximates the `localeCompare` the web client orders the same credits by:
/// case folded, and an accent sorting with its base letter rather than after
/// every unaccented title. A locale that alphabetizes an accented letter in its
/// own right — Slovak sorts `Č` after `C` — still parts company with this.
fn collation_key(title: &str) -> String {
    title
        .chars()
        .flat_map(char::to_lowercase)
        .map(|c| match c {
            'á' | 'à' | 'â' | 'ä' | 'ã' | 'å' | 'ā' | 'ă' | 'ą' => 'a',
            'ç' | 'ć' | 'č' => 'c',
            'ď' | 'đ' => 'd',
            'é' | 'è' | 'ê' | 'ë' | 'ē' | 'ė' | 'ę' | 'ě' => 'e',
            'ğ' => 'g',
            'í' | 'ì' | 'î' | 'ï' | 'ī' | 'į' => 'i',
            'ĺ' | 'ľ' | 'ł' => 'l',
            'ń' | 'ň' | 'ñ' => 'n',
            'ó' | 'ò' | 'ô' | 'ö' | 'õ' | 'ø' | 'ō' | 'ő' => 'o',
            'ŕ' | 'ř' => 'r',
            'ś' | 'ş' | 'š' => 's',
            'ť' | 'ţ' => 't',
            'ú' | 'ù' | 'û' | 'ü' | 'ū' | 'ů' | 'ű' => 'u',
            'ý' | 'ÿ' => 'y',
            'ź' | 'ż' | 'ž' => 'z',
            other => other,
        })
        .collect()
}

/// A metric scale bar in the bottom-left corner. The bar length corresponds to a
/// "nice" ground distance (1/2/5 × 10ⁿ) close to a target on-screen width. Units
/// are the universal SI symbols (m/km), so no localization is needed.
fn draw_scale_bar(ctx: &Ctx, context: &Context, center_lat: f64) -> cairo::Result<f64> {
    // `meters_per_pixel` is in Web-Mercator metres, which are stretched by
    // 1/cos(latitude); correct to ground metres so the bar reads true distance.
    let ground_mpp = ctx.meters_per_pixel() * center_lat.to_radians().cos();

    if !(ground_mpp.is_finite() && ground_mpp > 0.0) {
        return Ok(0.0);
    }

    const TARGET_PX: f64 = 120.0;
    const BAR_WIDTH: f64 = 2.0;

    let nice_dist = nice_distance(ground_mpp * TARGET_PX);
    let bar_px = nice_dist / ground_mpp;

    let (value, unit) = if nice_dist >= 1000.0 {
        (nice_dist / 1000.0, "km")
    } else {
        (nice_dist, "m")
    };

    let label = format!("{} {unit}", format_number(value));

    let x0 = MARGIN;
    let baseline_y = ctx.size.height as f64 - MARGIN;
    let tick_h = 8.0;

    // Staple-shaped path: tick up, across, tick up.
    let path = |context: &Context| {
        context.move_to(x0, baseline_y - tick_h);
        context.line_to(x0, baseline_y);
        context.line_to(x0 + bar_px, baseline_y);
        context.line_to(x0 + bar_px, baseline_y - tick_h);
    };

    context.save()?;
    context.set_dash(&[], 0.0);

    // White halo underneath, rounded like the other decorations' outlines,
    // then the black bar on top, its ends kept exact.
    path(context);
    context.set_line_cap(LineCap::Round);
    context.set_line_join(LineJoin::Round);
    context.set_source_color_a(colors::WHITE, HALO_OPACITY);
    context.set_line_width(2.0f64.mul_add(HALO, BAR_WIDTH));
    context.stroke()?;

    path(context);
    context.set_line_cap(LineCap::Butt);
    context.set_line_join(LineJoin::Miter);
    context.set_source_color(colors::BLACK);
    context.set_line_width(BAR_WIDTH);
    context.stroke()?;
    context.restore()?;

    draw_text(
        context,
        None,
        // Label centered above the bar.
        &Point::new(x0 + bar_px / 2.0, baseline_y - tick_h - 11.0),
        &label,
        &TextOptions {
            placements: &[(0.0, 0.0)],
            flo: FontAndLayoutOptions {
                size: 13.0,
                ..Default::default()
            },
            halo_width: HALO,
            halo_opacity: HALO_OPACITY,
            ..Default::default()
        },
    )?;

    // The label is centered over the bar, so it is what reaches furthest right
    // whenever it is wider than the bar itself.
    let label_w = measure_text_width(&label, 13.0);

    Ok((x0 + bar_px).max(x0 + bar_px / 2.0 + label_w / 2.0))
}

/// A static north arrow in the top-right corner. Exports are always north-up
/// (no bearing), so this is a fixed up-pointing glyph with the (localized) north
/// label beneath it — e.g. "N" (north) or "S" (sever, Slovak).
fn draw_north_arrow(ctx: &Ctx, context: &Context, label: &str) -> cairo::Result<()> {
    let arrow_w = 18.0;
    let arrow_h = 22.0;
    // Depth of the concave notch cut up into the bottom edge.
    let notch = 5.0;
    let mut top = MARGIN;

    let cx = ctx.size.width as f64 - MARGIN - arrow_w / 2.0;

    draw_text(
        context,
        None,
        &Point::new(cx, top + 10.0),
        label,
        &TextOptions {
            placements: &[(0.0, 0.0)],
            flo: FontAndLayoutOptions {
                size: 14.0,
                weight: cosmic_text::Weight::BOLD,
                ..Default::default()
            },
            halo_width: HALO,
            halo_opacity: HALO_OPACITY,
            ..Default::default()
        },
    )?;

    top += 22.0;

    context.save()?;
    context.set_line_join(LineJoin::Round);
    context.set_dash(&[], 0.0);

    // Navigation-style arrowhead: tip at top, two wide base corners, and a
    // concave notch raised up into the middle of the bottom edge.
    context.move_to(cx, top);
    context.line_to(cx + arrow_w / 2.0, top + arrow_h);
    context.line_to(cx, top + arrow_h - notch);
    context.line_to(cx - arrow_w / 2.0, top + arrow_h);
    context.close_path();

    // White halo, then fill black.
    context.set_source_color_a(colors::WHITE, HALO_OPACITY);
    // Half the stroke lies inside the filled arrow.
    context.set_line_width(2.0 * HALO);
    context.stroke_preserve()?;
    context.set_source_color(colors::BLACK);
    context.fill()?;
    context.restore()?;

    Ok(())
}

/// The portal logo in the top-left corner, the one corner no other decoration
/// takes. Placed by its ink, as the SVG canvas has padding of its own.
fn draw_logo(context: &Context, logo: Logo) -> cairo::Result<()> {
    const HEIGHT: f64 = 28.0;

    let svg: &'static [u8] = match logo {
        Logo::Sk => include_bytes!("../logos/freemap-sk.svg"),
        Logo::Eu => include_bytes!("../logos/freemap-eu.svg"),
    };

    let stream = gio::MemoryInputStream::from_bytes(&glib::Bytes::from_static(svg));

    let handle = rsvg::Loader::new()
        .read_stream(&stream, None::<&gio::File>, None::<&gio::Cancellable>)
        .expect("bundled logo is valid SVG");

    let renderer = rsvg::CairoRenderer::new(&handle);

    let aspect = renderer
        .intrinsic_dimensions()
        .vbox
        .map_or(4.0, |vb| vb.width() / vb.height());

    let viewport = Rectangle::new(0.0, 0.0, HEIGHT * aspect, HEIGHT);

    let (ink_x, ink_y) = visible_origin(&renderer, &viewport)?;

    context.save()?;
    context.translate(MARGIN - ink_x, MARGIN - ink_y);

    let result = renderer
        .render_document(context, &viewport)
        .map_err(|_| cairo::Error::InvalidStatus);

    context.restore()?;

    result
}

/// Top-left corner of what the document visibly paints within `viewport`.
/// Measured on a raster: librsvg's ink extents count shapes the viewport clips
/// away, and the logos carry some far outside it.
fn visible_origin(
    renderer: &rsvg::CairoRenderer,
    viewport: &Rectangle,
) -> cairo::Result<(f64, f64)> {
    // Sub-pixel precision, and a threshold past the anti-aliased fringe.
    const SCALE: f64 = 4.0;
    const MIN_ALPHA: u8 = 64;

    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a logo viewport is a few hundred pixels"
    )]
    let (w, h) = (
        (viewport.width() * SCALE).ceil() as usize,
        (viewport.height() * SCALE).ceil() as usize,
    );

    let mut surface = cairo::ImageSurface::create(
        cairo::Format::ARgb32,
        i32::try_from(w).map_err(|_| cairo::Error::InvalidSize)?,
        i32::try_from(h).map_err(|_| cairo::Error::InvalidSize)?,
    )?;

    {
        let context = Context::new(&surface)?;
        context.scale(SCALE, SCALE);

        renderer
            .render_document(&context, viewport)
            .map_err(|_| cairo::Error::InvalidStatus)?;
    }

    #[expect(clippy::cast_sign_loss, reason = "a stride is positive")]
    let stride = surface.stride() as usize;

    let data = surface.data().map_err(|_| cairo::Error::SurfaceFinished)?;

    let opaque = |x: usize, y: usize| data[y * stride + x * 4 + 3] >= MIN_ALPHA;

    let left = (0..w).find(|&x| (0..h).any(|y| opaque(x, y))).unwrap_or(0);
    let top = (0..h).find(|&y| (0..w).any(|x| opaque(x, y))).unwrap_or(0);

    #[expect(clippy::cast_precision_loss, reason = "a few hundred pixels")]
    Ok((left as f64 / SCALE, top as f64 / SCALE))
}

/// Attribution text, right-aligned in the bottom-right corner, wrapped onto as
/// many lines as the image width needs and stacked upwards from the margin.
///
/// `scale_bar_right` is how far the scale bar reaches from the left edge, or
/// `0.0` when none was drawn: it narrows the width the lines wrap to, so they
/// keep clear of the bar they share the bottom of the image with. A single
/// credit wider than what is left still overflows it — no name is broken in
/// half to fit.
fn draw_attribution(
    ctx: &Ctx,
    context: &Context,
    credits: &[String],
    scale_bar_right: f64,
) -> cairo::Result<()> {
    const SIZE: f64 = 14.0;
    const LINE_HEIGHT: f64 = SIZE * 1.25;
    const GAP: f64 = 8.0;

    let left = if scale_bar_right > 0.0 {
        scale_bar_right + GAP
    } else {
        MARGIN
    };

    let available = (ctx.size.width as f64 - MARGIN - left).max(1.0);

    let lines = wrap_attribution(credits, SIZE, available);

    // The block grows upward from the bottom margin, so a caller sending enough
    // credits would paper over the map and run off the top. Keep what fits.
    let fits = ((ctx.size.height as f64 - MARGIN - MARGIN) / LINE_HEIGHT) as usize;
    let lines = &lines[lines.len().saturating_sub(fits.max(1))..];

    for (i, line) in lines.iter().enumerate() {
        // Measured per line, because `draw_text` centers on the point and only an
        // offset of half the line's own width right-aligns it.
        let width = measure_text_width(line, SIZE);

        let from_bottom = (lines.len() - 1 - i) as f64 * LINE_HEIGHT;

        draw_text(
            context,
            None,
            &Point::new(
                ctx.size.width as f64 - MARGIN - width / 2.0,
                ctx.size.height as f64 - MARGIN - SIZE / 2.0 - from_bottom,
            ),
            line,
            &TextOptions {
                placements: &[(0.0, 0.0)],
                flo: FontAndLayoutOptions {
                    size: SIZE,
                    // Wrapped above instead, so each line can be right-aligned
                    // against its own measured width.
                    max_width: f64::INFINITY,
                    ..Default::default()
                },
                halo_width: HALO,
                halo_opacity: HALO_OPACITY,
                ..Default::default()
            },
        )?;
    }

    Ok(())
}

/// Greedily packs the credits into lines no wider than `available`, joining
/// them with ", ". A single credit too wide for that is left to overflow rather
/// than broken mid-name.
fn wrap_attribution(credits: &[String], size: f64, available: f64) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();

    for credit in credits {
        match lines.last_mut() {
            Some(line) if measure_text_width(&format!("{line}, {credit}"), size) <= available => {
                line.push_str(", ");
                line.push_str(credit);
            }
            _ => lines.push(credit.clone()),
        }
    }

    lines
}

/// Round `raw` (in metres) down to a "nice" cartographic value: 1, 2 or 5 times
/// a power of ten.
fn nice_distance(raw: f64) -> f64 {
    let pow = 10f64.powf(raw.log10().floor());
    let frac = raw / pow;

    let nice = if frac >= 5.0 {
        5.0
    } else if frac >= 2.0 {
        2.0
    } else {
        1.0
    };

    nice * pow
}

/// Format a number without a trailing `.0` for whole values.
fn format_number(v: f64) -> String {
    if v.fract() == 0.0 {
        format!("{}", v as i64)
    } else {
        format!("{v}")
    }
}

/// Width of `text` at `size` on one line, so callers can align it.
fn measure_text_width(text: &str, size: f64) -> f64 {
    measure_line(
        text,
        &FontAndLayoutOptions {
            size,
            ..Default::default()
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        collections::{BTreeMap, HashMap},
        sync::Arc,
    };

    /// The burnt-in line and the web client's list are read side by side, so
    /// they have to agree: the caller's own credits, then OSM, then the datasets
    /// alphabetically, then the global fallback.
    #[test]
    fn credits_read_from_the_map_outwards() {
        let titles: BTreeMap<String, Vec<String>> = [
            ("osm", vec!["© OpenStreetMap contributors"]),
            ("shading:at", vec!["ALS DTM Austria"]),
            ("shading:sk", vec!["DMR 5.0: ÚGKK SR"]),
            // The same DEM contoured, which must not be named twice.
            ("contours:sk", vec!["DMR 5.0: ÚGKK SR"]),
            ("shading:_", vec!["GEDTM30"]),
        ]
        .into_iter()
        .map(|(code, titles)| {
            (
                code.to_owned(),
                titles.into_iter().map(str::to_owned).collect(),
            )
        })
        .collect();

        let mut attribution = Attribution::default();
        attribution.add_shading("_");
        attribution.add_shading("sk");
        attribution.add_contours("sk");
        attribution.add_shading("at");
        attribution.add_osm();

        let decoration = AttributionDecoration {
            extra: vec!["OSRM / FOSSGIS e.\u{a0}V.".to_owned()],
            catalog: Arc::new(titles),
            // The app says OpenStreetMap's credit in the reader's language.
            overrides: [(
                "osm".to_owned(),
                "©\u{a0}prispievatelia OpenStreetMap".to_owned(),
            )]
            .into_iter()
            .collect(),
            // One shared with the map's own shading, named once.
            background: vec!["DMR 5.0: ÚGKK SR".to_owned(), "GKÚ, NLC".to_owned()],
        };

        assert_eq!(
            compose_attribution(&decoration, &attribution),
            [
                FREEMAP,
                "OSRM / FOSSGIS e.\u{a0}V.",
                "©\u{a0}prispievatelia OpenStreetMap",
                "ALS DTM Austria",
                "DMR 5.0: ÚGKK SR",
                "GKÚ, NLC",
                "GEDTM30",
            ]
        );
    }

    /// A code the catalog cannot name adds nothing to the drawn line: the export
    /// reports it separately, and a raw code means nothing burnt into a picture.
    #[test]
    fn an_unresolvable_code_adds_nothing() {
        let mut attribution = Attribution::default();
        attribution.add_shading("at");

        let decoration = AttributionDecoration {
            extra: Vec::new(),
            catalog: Arc::new(BTreeMap::new()),
            overrides: HashMap::new(),
            background: Vec::new(),
        };

        assert_eq!(compose_attribution(&decoration, &attribution), [FREEMAP]);
    }

    #[test]
    #[allow(clippy::float_cmp)] // nice_distance returns exact 1/2/5 multiples
    fn nice_distance_rounds_to_1_2_5() {
        assert_eq!(nice_distance(1.0), 1.0);
        assert_eq!(nice_distance(1.4), 1.0);
        assert_eq!(nice_distance(1.5), 1.0);
        assert_eq!(nice_distance(2.3), 2.0);
        assert_eq!(nice_distance(4.9), 2.0);
        assert_eq!(nice_distance(5.0), 5.0);
        assert_eq!(nice_distance(9.9), 5.0);
        assert_eq!(nice_distance(120.0), 100.0);
        assert_eq!(nice_distance(640.0), 500.0);
        assert_eq!(nice_distance(2300.0), 2000.0);
        assert_eq!(nice_distance(0.7), 0.5);
    }

    #[test]
    #[expect(clippy::cast_sign_loss, reason = "a stride is positive")]
    fn logos_sit_at_the_margin() {
        let surface = cairo::ImageSurface::create(cairo::Format::ARgb32, 200, 60).expect("surface");
        let context = Context::new(&surface).expect("context");

        draw_logo(&context, Logo::Eu).expect("eu logo");
        draw_logo(&context, Logo::Sk).expect("sk logo");

        drop(context);

        let stride = surface.stride() as usize;
        let data = surface.take_data().expect("surface data");

        let inked = |x: usize, y: usize| data[y * stride + x * 4 + 3] >= 64;

        let left = (0..200)
            .find(|&x| (0..60).any(|y| inked(x, y)))
            .expect("ink");
        let top = (0..60)
            .find(|&y| (0..200).any(|x| inked(x, y)))
            .expect("ink");

        // Within the anti-aliased pixel of the margin.
        assert!(
            (11..=12).contains(&left) && (11..=12).contains(&top),
            "{left},{top}"
        );
    }

    #[test]
    fn format_number_strips_trailing_zero() {
        assert_eq!(format_number(500.0), "500");
        assert_eq!(format_number(2.0), "2");
        assert_eq!(format_number(0.5), "0.5");
    }
}
