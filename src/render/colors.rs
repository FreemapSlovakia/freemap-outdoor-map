use cairo::Context;

pub type Color = (f64, f64, f64);

const M: i64 = 1_000_000;

pub const fn hsl_to_rgb(h: u16, s: u8, l: u8) -> Color {
    let h = h as i64 * M / 360; // Convert to range [0, 1]
    let s = s as i64 * M / 100; // Convert to range [0, 1]
    let l = l as i64 * M / 100; // Convert to range [0, 1]

    let (r, g, b) = if s == 0 {
        (l, l, l) // Achromatic
    } else {
        let q = if l < M / 2 {
            l * (M + s) / M
        } else {
            l + s - l * s / M
        };

        let p = 2 * l - q;
        (
            hue_to_rgb(p, q, h + M / 3),
            hue_to_rgb(p, q, h),
            hue_to_rgb(p, q, h - M / 3),
        )
    };

    const INV_255: f64 = 1.0 / 255.0;
    (
        (r * 255 / M) as f64 * INV_255,
        (g * 255 / M) as f64 * INV_255,
        (b * 255 / M) as f64 * INV_255,
    )
}

const fn hue_to_rgb(p: i64, q: i64, mut t: i64) -> i64 {
    if t < 0 {
        t += M;
    }

    if t > M {
        t -= M;
    }

    if t < M / 6 {
        p + (q - p) * 6 * t / M
    } else if t < M / 2 {
        q
    } else if t < M * 2 / 3 {
        p + (q - p) * (M * 2 / 3 - t) * 6 / M
    } else {
        p
    }
}

pub const fn parse_color(color: &str) -> Color {
    let bytes = color.as_bytes();

    assert!(!bytes.is_empty(), "empty color");
    const INV_255: f64 = 1.0 / 255.0;

    #[inline]
    const fn is_digit(b: u8) -> bool {
        b'0' <= b && b <= b'9'
    }

    #[inline]
    const fn skip_spaces(bytes: &[u8], mut i: usize) -> usize {
        while i < bytes.len() && bytes[i] == b' ' {
            i += 1;
        }
        i
    }

    #[inline]
    const fn expect(bytes: &[u8], i: usize, c: u8) -> usize {
        assert!(!(i >= bytes.len() || bytes[i] != c), "invalid color");
        i + 1
    }

    #[inline]
    const fn parse_uint(bytes: &[u8], mut i: usize) -> (i64, usize) {
        assert!(i < bytes.len() && is_digit(bytes[i]), "invalid number");

        let mut v: i64 = 0;

        while i < bytes.len() && is_digit(bytes[i]) {
            v = v * 10 + (bytes[i] - b'0') as i64;
            i += 1;
        }

        (v, i)
    }

    #[inline]
    const fn hex(c: u8) -> i64 {
        match c {
            b'0'..=b'9' => (c - b'0') as i64,
            b'a'..=b'f' => (10 + c - b'a') as i64,
            b'A'..=b'F' => (10 + c - b'A') as i64,
            _ => panic!("invalid hex"),
        }
    }

    if bytes[0] == b'#' {
        assert!(bytes.len() == 7, "invalid hex length");
        let r = (hex(bytes[1]) << 4) | hex(bytes[2]);
        let g = (hex(bytes[3]) << 4) | hex(bytes[4]);
        let b = (hex(bytes[5]) << 4) | hex(bytes[6]);
        return (r as f64 * INV_255, g as f64 * INV_255, b as f64 * INV_255);
    }

    if bytes.len() >= 4
        && bytes[0] == b'h'
        && bytes[1] == b's'
        && bytes[2] == b'l'
        && bytes[3] == b'('
    {
        let mut i = 4;
        let (h, j) = parse_uint(bytes, i);
        i = skip_spaces(bytes, j);
        i = expect(bytes, i, b',');
        i = skip_spaces(bytes, i);
        let (s, j) = parse_uint(bytes, i);
        i = expect(bytes, j, b'%');
        i = skip_spaces(bytes, i);
        i = expect(bytes, i, b',');
        i = skip_spaces(bytes, i);
        let (l, j) = parse_uint(bytes, i);
        i = expect(bytes, j, b'%');
        i = skip_spaces(bytes, i);
        i = expect(bytes, i, b')');
        assert!(i == bytes.len(), "trailing characters");
        return hsl_to_rgb(h as u16, s as u8, l as u8);
    }

    if bytes.len() >= 4
        && bytes[0] == b'r'
        && bytes[1] == b'g'
        && bytes[2] == b'b'
        && bytes[3] == b'('
    {
        let mut i = 4;
        let (r, j) = parse_uint(bytes, i);
        i = skip_spaces(bytes, j);
        i = expect(bytes, i, b',');
        i = skip_spaces(bytes, i);
        let (g, j) = parse_uint(bytes, i);
        i = skip_spaces(bytes, j);
        i = expect(bytes, i, b',');
        i = skip_spaces(bytes, i);
        let (b, j) = parse_uint(bytes, i);
        i = skip_spaces(bytes, j);
        i = expect(bytes, i, b')');
        assert!(i == bytes.len(), "trailing characters");
        return (r as f64 * INV_255, g as f64 * INV_255, b as f64 * INV_255);
    }

    panic!("unknown color format")
}

/// POI icon tints, chosen per category by `Category::icon_color`.
///
/// Hex only: these go into a librsvg user stylesheet via [`rgb_hex`], and older librsvg
/// (the production server's included) silently drops `hsl()` there, leaving icons black.
///
/// Almost nothing is tinted. Colouring every category turned a town tile into a
/// patchwork, and gastronomy alone is about a third of a city centre's POIs, so a warm
/// tint there already fills it.
pub const POI_BLACK: Color = BLACK;
/// Hex, not [`WATER_LABEL`]'s hsl: that rounds to `#0065ff`, one off the blue the water
/// icons carry in their own `fill`, so the tint would repaint them all for nothing.
pub const POI_WATER: Color = parse_color("#0064ff");
/// Dark because sport POIs sit on green landcover, where a lighter green vanishes.
pub const POI_SPORT: Color = parse_color("hsl(125, 55%, 24%)");
/// Violet rather than navy, which shares a hue family with [`POI_WATER`].
pub const POI_ACCOMMODATION: Color = parse_color("hsl(252, 42%, 38%)");
/// Town-only POIs. Above ~45% lightness these wash out against built-up grey.
pub const POI_MUTED: Color = parse_color("hsl(0, 0%, 30%)");
pub const POI_GASTRO: Color = parse_color("hsl(24, 65%, 28%)");
pub const POI_HEALTH: Color = parse_color("hsl(0, 72%, 42%)");
/// Things across a path that you have to get round.
pub const POI_OBSTACLE: Color = parse_color("#ff0000");
/// The green the tree icons are drawn in; [`TREE`] is the brighter green that labels
/// them, shared with the landcover trees.
pub const POI_TREE: Color = parse_color("#107010");
pub const POI_VOLCANO: Color = parse_color("#c30404");
/// Glow on a POI you may not get into. A light red - the full `#ff0000` of
/// `images/no_foot_bicycle.svg` shouted once it was stroked this wide.
pub const ACCESS_RESTRICTED: Color = parse_color("#ff8080");

/// Hex is the only form safe in an rsvg user stylesheet - see the POI tints above.
pub fn rgb_hex(color: Color) -> String {
    let (r, g, b) = color;

    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "color components are in 0.0..=1.0"
    )]
    let to_u8 = |c: f64| (c * 255.0).round() as u8;

    format!("#{:02x}{:02x}{:02x}", to_u8(r), to_u8(g), to_u8(b))
}

pub const ADMIN_BORDER: Color = parse_color("hsl(278, 100%, 50%)");
pub const AEROWAY: Color = parse_color("hsl(260, 10%, 50%)");
pub const ALLOTMENTS: Color = parse_color("hsl(50, 45%, 88%)");
/// `ROAD`, paled for the surface under the road lines.
pub const AREA_HIGHWAY: Color = parse_color("hsl(40, 25%, 87%)");
pub const AREA_LABEL: Color = parse_color("hsl(0, 0%, 33%)");
pub const BEACH: Color = parse_color("hsl(60, 90%, 85%)");
pub const BROWNFIELD: Color = parse_color("hsl(30, 30%, 68%)");
pub const BUILDING: Color = parse_color("hsl(0, 0%, 50%)");
/// A construction-site board's yellow and black, both muted.
pub const BUILDING_CONSTRUCTION: Color = parse_color("hsl(50, 35%, 82%)");
pub const BUILDING_CONSTRUCTION_STRIPE: Color = parse_color("hsl(0, 0%, 68%)");
pub const BRIDLEWAY: Color = parse_color("hsl(120, 50%, 30%)");
pub const BRIDLEWAY2: Color = parse_color("hsl(120, 50%, 80%)");
pub const COLLEGE: Color = parse_color("hsl(60, 85%, 92%)");
pub const COMMERCIAL: Color = parse_color("hsl(320, 40%, 90%)");
pub const CONTOUR: Color = parse_color("hsl(0, 0%, 0%)");
pub const CYCLEWAY: Color = parse_color("hsl(282, 100%, 50%)");
pub const DAM: Color = parse_color("hsl(0, 0%, 70%)");
pub const FARMLAND: Color = parse_color("hsl(60, 70%, 95%)");
pub const FARMYARD: Color = parse_color("hsl(50, 44%, 85%)");
pub const FERRY: Color = parse_color("hsl(240, 100%, 60%)");
pub const FOREST: Color = parse_color("hsl(110, 60%, 83%)");
pub const GLOW: Color = parse_color("hsl(0, 33%, 70%)");
pub const GRASSY: Color = parse_color("hsl(100, 100%, 93%)");
pub const RECREATION_GROUND: Color = parse_color("hsl(90, 100%, 95%)");
pub const HEATH: Color = parse_color("hsl(85, 60%, 85%)");
pub const HOSPITAL: Color = parse_color("hsl(50, 85%, 92%)");
pub const INDUSTRIAL: Color = parse_color("hsl(0, 0%, 85%)");
pub const LANDFILL: Color = parse_color("hsl(0, 30%, 75%)");
pub const MILITARY: Color = parse_color("hsl(0, 96%, 39%)");
pub const ORCHARD: Color = parse_color("hsl(90, 75%, 85%)");
pub const PARKING_STROKE: Color = parse_color("hsl(0, 30%, 75%)");
pub const PARKING: Color = parse_color("hsl(0, 20%, 88%)");
pub const PIER: Color = parse_color("hsl(0, 0%, 0%)");
pub const PIPELINE: Color = parse_color("hsl(0, 0%, 50%)");
pub const PISTE: Color = parse_color("hsl(0, 100%, 100%)");
pub const PISTE_UNKNOWN: Color = parse_color("hsl(0, 0%, 62%)");
pub const PISTE_DOWNHILL: Color = WINTER_SPORTS;
/// Every piste type but downhill.
pub const PISTE_OTHER: Color = parse_color("hsl(280, 40%, 50%)");
pub const PITCH_STROKE: Color = parse_color("hsl(110, 35%, 50%)");
pub const PITCH: Color = parse_color("hsl(110, 35%, 75%)");
/// Golf course parts, against the `PITCH` green of the course: rough darker,
/// fairway lighter, greens and tees lightest.
pub const GOLF_ROUGH: Color = parse_color("hsl(110, 30%, 69%)");
pub const GOLF_FAIRWAY: Color = parse_color("hsl(110, 45%, 81%)");
pub const GOLF_GREEN: Color = parse_color("hsl(110, 55%, 87%)");
/// `PITCH`, paled: the pitches inside draw on top of it.
pub const SPORTS_CENTRE: Color = parse_color("hsl(110, 30%, 87%)");
pub const POWER_LINE: Color = parse_color("hsl(0, 0%, 0%)");
pub const POWER_LINE_MINOR: Color = parse_color("hsl(0, 0%, 50%)");
pub const PROTECTED: Color = parse_color("hsl(120, 75%, 25%)");
pub const TREE: Color = parse_color("hsl(120, 100%, 31%)");
pub const SPECIAL_PARK: Color = parse_color("hsl(330, 75%, 25%)");
pub const GLACIER: Color = parse_color("hsl(216, 65%, 90%)");
pub const QUARRY: Color = parse_color("hsl(0, 0%, 78%)");
pub const RESIDENTIAL: Color = parse_color("hsl(100, 0%, 91%)");
pub const ROAD: Color = parse_color("hsl(40, 60%, 50%)");
/// SAC hiking scale T1..T6, easy to hard. Indexed by the `sac_scale` enumerate
/// minus one. Ordered as a single green-to-red ramp so the grade reads off the
/// colour without a legend.
pub const SAC_SCALE: [Color; 6] = [
    parse_color("hsl(150, 50%, 45%)"),
    parse_color("hsl(68, 70%, 42%)"),
    parse_color("hsl(42, 95%, 48%)"),
    parse_color("hsl(22, 95%, 50%)"),
    parse_color("hsl(0, 85%, 48%)"),
    parse_color("hsl(348, 75%, 33%)"),
];
/// OSM `mtb:scale`, 0 (easiest) to 6. Indexed by the enumerate minus one.
pub const MTB_SCALE: [Color; 7] = [
    parse_color("hsl(150, 50%, 45%)"),
    parse_color("hsl(95, 60%, 40%)"),
    parse_color("hsl(58, 80%, 44%)"),
    parse_color("hsl(38, 95%, 48%)"),
    parse_color("hsl(20, 95%, 50%)"),
    parse_color("hsl(2, 85%, 47%)"),
    parse_color("hsl(340, 70%, 34%)"),
];
/// OSM `piste:difficulty`, novice to extreme. Not the piste colours of any one
/// country's signage — those disagree between Europe and North America — but
/// the same green-to-red ramp the other grades use.
pub const PISTE_DIFFICULTY: [Color; 7] = [
    parse_color("hsl(150, 50%, 45%)"),
    parse_color("hsl(100, 58%, 40%)"),
    parse_color("hsl(52, 85%, 45%)"),
    parse_color("hsl(30, 95%, 50%)"),
    parse_color("hsl(8, 88%, 48%)"),
    parse_color("hsl(330, 60%, 42%)"),
    parse_color("hsl(300, 55%, 30%)"),
];
/// OSM `via_ferrata_scale`, 0 (easiest) to 6 — the same seven steps as
/// `mtb:scale`, and deliberately the same ramp: both are alpine difficulty read
/// off a path, and a reader moving between the two overlays should not have to
/// relearn the colours.
pub const VIA_FERRATA_SCALE: [Color; 7] = MTB_SCALE;
/// OSM `smoothness`, excellent to impassable. Indexed by the enumerate minus one.
pub const SMOOTHNESS: [Color; 8] = [
    parse_color("hsl(165, 55%, 42%)"),
    parse_color("hsl(120, 50%, 42%)"),
    parse_color("hsl(68, 70%, 42%)"),
    parse_color("hsl(45, 95%, 48%)"),
    parse_color("hsl(28, 95%, 50%)"),
    parse_color("hsl(10, 88%, 50%)"),
    parse_color("hsl(0, 80%, 40%)"),
    parse_color("hsl(330, 60%, 30%)"),
];
pub const SCREE: Color = parse_color("hsl(0, 0%, 90%)");
pub const SCRUB: Color = parse_color("hsl(100, 70%, 86%)");
pub const SILO_STROKE: Color = parse_color("hsl(50, 20%, 30%)");
pub const SILO: Color = parse_color("hsl(50, 20%, 50%)");
pub const SUPERROAD: Color = parse_color("hsl(10, 60%, 60%)");
pub const TRACK: Color = parse_color("hsl(0, 33%, 25%)");
pub const WATER_LABEL_HALO: Color = parse_color("hsl(216, 30%, 100%)");
pub const WATER_LABEL: Color = parse_color("hsl(216, 100%, 50%)");
pub const WATER_SLIDE: Color = parse_color("hsl(180, 50%, 50%)");
pub const WATER: Color = parse_color("hsl(216, 65%, 70%)");
/// Ski resort boundary and its downhill pistes, so a resort and its slopes read as one.
/// [`WATER`]'s hue, darker so a piste does not pass for a stream.
pub const WINTER_SPORTS: Color = parse_color("hsl(216, 70%, 58%)");
pub const RAIL_GLOW: Color = parse_color("hsl(0, 100%, 100%)");
pub const TRAM: Color = parse_color("hsl(0, 0%, 20%)");
pub const RAILWAY_DISUSED: Color = parse_color("hsl(0, 0%, 66%)");
pub const RAIL: Color = parse_color("hsl(0, 0%, 0%)");
pub const CONSTRUCTION_ROAD_1: Color = parse_color("hsl(60, 100%, 50%)");
pub const CONSTRUCTION_ROAD_2: Color = parse_color("hsl(0, 0%, 40%)");
pub const LOCALITY_LABEL: Color = parse_color("hsl(0, 0%, 40%)");
pub const BARRIERWAY: Color = parse_color("hsl(0, 100%, 50%)");
pub const BLACK: Color = parse_color("hsl(0, 0%, 0%)");
pub const WHITE: Color = parse_color("hsl(0, 100%, 100%)");
pub const SOLAR_BG: Color = parse_color("hsl(250, 63%, 60%)");
pub const SOLAR_FG: Color = parse_color("hsl(250, 57%, 76%)");
pub const DAM_LINE: Color = parse_color("hsl(0, 0%, 40%)");
pub const SOLAR_PLANT_BORDER: Color = parse_color("hsl(250, 60%, 50%)");

pub trait ContextExt {
    fn set_source_color(&self, color: Color);

    fn set_source_color_a(&self, color: Color, alpha: f64);
}

impl ContextExt for Context {
    fn set_source_color(&self, color: Color) {
        self.set_source_rgb(color.0, color.1, color.2);
    }

    fn set_source_color_a(&self, color: Color, alpha: f64) {
        self.set_source_rgba(color.0, color.1, color.2, alpha);
    }
}
