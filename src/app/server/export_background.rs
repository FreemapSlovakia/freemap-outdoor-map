use crate::render::{ATTRIBUTION_HEADER, Background, bbox_size_in_pixels, lengthen_code};
use futures_util::{StreamExt as _, TryStreamExt as _, stream};
use geo::Rect;
use image::{RgbaImage, imageops::FilterType};
use reqwest::{Client, StatusCode, Url};
use serde::Deserialize;
use std::{
    collections::{BTreeSet, HashMap},
    sync::Arc,
    time::Duration,
};

/// An XYZ raster drawn beneath the export.
#[derive(Deserialize, Debug)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ExportBackground {
    /// Tile URL template with `{z}`, `{x}` and `{y}`.
    url: String,
    /// The raster's highest native zoom; past it, its tiles are scaled up.
    max_zoom: u8,
    /// The tile server's `GET /licenses`, resolving the codes its tiles send in
    /// `X-Attribution`. Absent, the client credits the raster itself.
    licenses_url: Option<String>,
    /// The export request's `Authorization`, sent with each tile so the tile
    /// server's premium zooms stay its own to grant.
    #[serde(skip)]
    pub authorization: Option<String>,
}

/// What the background drew from: its tiles' codes, as their server spells them,
/// and the titles they resolved to.
pub struct BackgroundCredits {
    pub codes: BTreeSet<String>,
    pub titles: Vec<String>,
}

const TILE_SIZE: u32 = 256;

const CONCURRENCY: usize = 8;

/// Mosaic pixels above which the tile zoom steps down; four bytes each, held
/// twice while drawn (the mosaic and its cairo copy).
const MAX_MOSAIC_PIXELS: u64 = 100_000_000;

/// Cairo's limit on an image surface's side.
///
/// Both limits are copied in the web app's `printScale.ts`, which predicts the
/// tile zoom: change them together.
const MAX_MOSAIC_SIDE: u32 = 32_767;

const HALF_CIRCUMFERENCE: f64 = std::f64::consts::PI * 6_378_137.0;

pub fn http_client() -> Client {
    Client::builder()
        .user_agent(concat!("freemap-outdoor-map/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(60))
        // A redirect would lead past the host allowlist.
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .expect("http client")
}

impl ExportBackground {
    /// Whether every URL it names is on an allowed host. The renderer fetches
    /// them, so anything else would let a caller aim it at any address.
    pub fn is_allowed(&self, hosts: &[String]) -> bool {
        const MAX_LEN: usize = 8000;

        // Placeholders only in the path: in the host or port they would aim the
        // tile requests somewhere the check below never saw.
        let authority_end = self.url.split_once("://").map_or(0, |(scheme, rest)| {
            scheme.len() + 3 + rest.find('/').unwrap_or(rest.len())
        });

        let template_ok = self.url.len() <= MAX_LEN
            && ["{z}", "{x}", "{y}"].iter().all(|p| self.url.contains(p))
            && !self.url[..authority_end].contains('{')
            && self.max_zoom <= 24;

        template_ok
            && allowed_url(&tile_url(&self.url, 0, 0, 0), hosts)
            && self
                .licenses_url
                .as_ref()
                .is_none_or(|url| url.len() <= MAX_LEN && allowed_url(url, hosts))
    }

    /// Fetches the tiles covering `bbox` (EPSG:3857) at the detail the output
    /// needs and stitches them into one mosaic placed in the map's logical
    /// pixels at `zoom`.
    pub async fn fetch(
        &self,
        client: &Client,
        bbox: Rect<f64>,
        zoom: u8,
        scale: f64,
    ) -> Result<(Background, BackgroundCredits), String> {
        let mut tile_zoom = (f64::from(zoom) + scale.log2())
            .round()
            .clamp(0.0, f64::from(self.max_zoom)) as u8;

        let range = loop {
            let range = TileRange::covering(bbox, tile_zoom);

            if (range.pixels() <= MAX_MOSAIC_PIXELS
                && range.columns() * TILE_SIZE <= MAX_MOSAIC_SIDE
                && range.rows() * TILE_SIZE <= MAX_MOSAIC_SIDE)
                || tile_zoom == 0
            {
                break range;
            }

            tile_zoom -= 1;
        };

        let width = range.columns() * TILE_SIZE;
        let height = range.rows() * TILE_SIZE;
        let stride = width as usize * 4;

        let mut data = vec![0_u8; stride * height as usize];

        let mut codes = BTreeSet::new();

        let mut tiles = stream::iter(range.tiles())
            .map(|(x, y)| async move {
                let tile = self.fetch_tile(client, tile_zoom, x, y).await?;

                Ok::<_, String>((x, y, tile))
            })
            .buffer_unordered(CONCURRENCY);

        while let Some((x, y, tile)) = tiles.try_next().await? {
            let Some((image, tile_codes)) = tile else {
                continue;
            };

            codes.extend(tile_codes);

            let left = (x - range.x0) as usize * TILE_SIZE as usize;
            let top = (y - range.y0) as usize * TILE_SIZE as usize;

            for (row, pixels) in image.rows().enumerate() {
                let start = (top + row) * stride + left * 4;

                for (i, px) in pixels.enumerate() {
                    let [r, g, b, a] = px.0;
                    let pre = |c: u8| ((u16::from(c) * u16::from(a) + 127) / 255) as u8;
                    let at = start + i * 4;

                    // Cairo's `ARgb32` is premultiplied BGRA on little-endian.
                    data[at..at + 4].copy_from_slice(&[pre(b), pre(g), pre(r), a]);
                }
            }
        }

        let titles = match &self.licenses_url {
            Some(url) if !codes.is_empty() => match fetch_titles(client, url, &codes).await {
                Ok(titles) => titles,
                Err(err) => {
                    // The image is still good; the client resolves the codes itself.
                    eprintln!("export background licences unavailable: {err}");

                    Vec::new()
                }
            },
            _ => Vec::new(),
        };

        let size = bbox_size_in_pixels(bbox, f64::from(zoom));

        let px_per_meter = f64::from(size.width) / bbox.width();

        let tile_span = 2.0 * HALF_CIRCUMFERENCE / f64::from(1_u32 << tile_zoom);

        let origin_x = f64::from(range.x0).mul_add(tile_span, -HALF_CIRCUMFERENCE);
        let origin_y = f64::from(range.y0).mul_add(-tile_span, HALF_CIRCUMFERENCE);

        Ok((
            Background {
                data: Arc::new(data),
                width: width as i32,
                height: height as i32,
                stride: stride as i32,
                origin: (
                    (origin_x - bbox.min().x) * px_per_meter,
                    (bbox.max().y - origin_y) * px_per_meter,
                ),
                pixel_size: tile_span / f64::from(TILE_SIZE) * px_per_meter,
            },
            BackgroundCredits { codes, titles },
        ))
    }

    /// A tile and its codes, or `None` where the server has none.
    async fn fetch_tile(
        &self,
        client: &Client,
        z: u8,
        x: u32,
        y: u32,
    ) -> Result<Option<(RgbaImage, Vec<String>)>, String> {
        let url = tile_url(&self.url, z, x, y);

        for attempt in 0.. {
            let mut req = client.get(&url);

            if let Some(authorization) = &self.authorization {
                req = req.header(reqwest::header::AUTHORIZATION, authorization);
            }

            let res = match req.send().await {
                Ok(res) => res,
                Err(err) if attempt < 3 => {
                    eprintln!("export background tile {z}/{x}/{y}: {err}; retrying");

                    tokio::time::sleep(Duration::from_millis(200 * (attempt + 1))).await;

                    continue;
                }
                Err(err) => return Err(format!("tile {z}/{x}/{y}: {err}")),
            };

            let status = res.status();

            if status == StatusCode::NOT_FOUND || status == StatusCode::NO_CONTENT {
                return Ok(None);
            }

            if status.is_server_error() && attempt < 3 {
                tokio::time::sleep(Duration::from_millis(200 * (attempt + 1))).await;

                continue;
            }

            if !status.is_success() {
                return Err(format!("tile {z}/{x}/{y}: HTTP {status}"));
            }

            let codes: Vec<String> = res
                .headers()
                .get_all(ATTRIBUTION_HEADER)
                .iter()
                .filter_map(|value| value.to_str().ok())
                .flat_map(|value| value.split(','))
                .map(str::trim)
                .filter(|code| !code.is_empty())
                .map(str::to_owned)
                .collect();

            let bytes = res
                .bytes()
                .await
                .map_err(|err| format!("tile {z}/{x}/{y}: {err}"))?;

            let image = tokio::task::spawn_blocking(move || decode_tile(&bytes))
                .await
                .map_err(|err| err.to_string())?
                .map_err(|err| format!("tile {z}/{x}/{y}: {err}"))?;

            return Ok(Some((image, codes)));
        }

        unreachable!("the loop returns")
    }
}

/// A tile at `TILE_SIZE`; a high-density one is scaled down to it.
fn decode_tile(bytes: &[u8]) -> Result<RgbaImage, image::ImageError> {
    let image = image::load_from_memory(bytes)?.to_rgba8();

    Ok(
        if image.width() == TILE_SIZE && image.height() == TILE_SIZE {
            image
        } else {
            image::imageops::resize(&image, TILE_SIZE, TILE_SIZE, FilterType::Triangle)
        },
    )
}

#[derive(Deserialize)]
struct License {
    title: String,
}

/// The titles `codes` stand for, each once; a code the dictionary lacks adds none.
async fn fetch_titles(
    client: &Client,
    url: &str,
    codes: &BTreeSet<String>,
) -> Result<Vec<String>, reqwest::Error> {
    let dictionary: HashMap<String, Vec<License>> = client
        .get(url)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;

    let mut titles: Vec<String> = Vec::new();

    for license in codes
        .iter()
        .filter_map(|code| dictionary.get(&lengthen_code(code)))
        .flatten()
    {
        if !titles.contains(&license.title) {
            titles.push(license.title.clone());
        }
    }

    Ok(titles)
}

#[allow(clippy::literal_string_with_formatting_args)] // XYZ placeholders
fn tile_url(template: &str, z: u8, x: u32, y: u32) -> String {
    template
        .replace("{z}", &z.to_string())
        .replace("{x}", &x.to_string())
        .replace("{y}", &y.to_string())
}

/// An `http(s)` URL on one of `hosts` or a subdomain of one, without credentials.
fn allowed_url(url: &str, hosts: &[String]) -> bool {
    let Ok(url) = Url::parse(url) else {
        return false;
    };

    let Some(host) = url.host_str() else {
        return false;
    };

    matches!(url.scheme(), "http" | "https")
        && url.username().is_empty()
        && url.password().is_none()
        && hosts.iter().map(|h| h.trim()).any(|allowed| {
            !allowed.is_empty()
                && (host.eq_ignore_ascii_case(allowed)
                    || host
                        .to_ascii_lowercase()
                        .ends_with(&format!(".{}", allowed.to_ascii_lowercase())))
        })
}

/// Tiles `x0..=x1` × `y0..=y1` at one zoom.
struct TileRange {
    x0: u32,
    x1: u32,
    y0: u32,
    y1: u32,
}

impl TileRange {
    fn covering(bbox: Rect<f64>, zoom: u8) -> Self {
        let n = 1_u32 << zoom;
        let span = 2.0 * HALF_CIRCUMFERENCE / f64::from(n);
        let max = f64::from(n - 1);

        // The far edges step back by a hair, so a box ending on a tile edge does
        // not take the whole next row.
        let tile = |meters: f64| (meters / span).floor().clamp(0.0, max) as u32;
        let tile_end = |meters: f64| (meters / span - 1e-9).floor().clamp(0.0, max) as u32;

        Self {
            x0: tile(bbox.min().x + HALF_CIRCUMFERENCE),
            x1: tile_end(bbox.max().x + HALF_CIRCUMFERENCE),
            y0: tile(HALF_CIRCUMFERENCE - bbox.max().y),
            y1: tile_end(HALF_CIRCUMFERENCE - bbox.min().y),
        }
    }

    const fn columns(&self) -> u32 {
        self.x1 - self.x0 + 1
    }

    const fn rows(&self) -> u32 {
        self.y1 - self.y0 + 1
    }

    fn pixels(&self) -> u64 {
        u64::from(self.columns()) * u64::from(self.rows()) * u64::from(TILE_SIZE * TILE_SIZE)
    }

    fn tiles(&self) -> impl Iterator<Item = (u32, u32)> + use<> {
        let (x0, x1, y0, y1) = (self.x0, self.x1, self.y0, self.y1);

        (y0..=y1).flat_map(move |y| (x0..=x1).map(move |x| (x, y)))
    }
}

#[cfg(test)]
mod tests {
    use super::{ExportBackground, TileRange, allowed_url};
    use geo::Rect;

    #[test]
    fn only_listed_hosts_and_their_subdomains_pass() {
        let hosts = vec!["tiles.freemap.sk".to_owned()];

        assert!(allowed_url(
            "https://ortofoto.tiles.freemap.sk/0/0/0.jpg",
            &hosts
        ));
        assert!(allowed_url("https://tiles.freemap.sk/x", &hosts));
        assert!(!allowed_url("https://eviltiles.freemap.sk/x", &hosts));
        assert!(!allowed_url("https://tiles.freemap.sk.evil.com/x", &hosts));
        assert!(!allowed_url("https://a@tiles.freemap.sk/x", &hosts));
        assert!(!allowed_url("file:///etc/passwd", &hosts));
        assert!(!allowed_url("https://tiles.freemap.sk/x", &[]));
    }

    #[test]
    fn placeholders_pass_only_in_the_path() {
        let hosts = vec!["tiles.freemap.sk".to_owned()];

        let background = |url: &str| ExportBackground {
            url: url.to_owned(),
            max_zoom: 18,
            licenses_url: None,
            authorization: None,
        };

        assert!(background("https://tiles.freemap.sk/{z}/{x}/{y}.png").is_allowed(&hosts));
        assert!(!background("https://tiles.freemap.sk:{x}{y}/{z}").is_allowed(&hosts));
        assert!(!background("https://{z}.tiles.freemap.sk/{x}/{y}").is_allowed(&hosts));
    }

    #[test]
    fn a_box_on_tile_edges_takes_only_its_tiles() {
        let half = super::HALF_CIRCUMFERENCE;

        // The north-west quarter of the world at zoom 1 is tile 0/0 alone.
        let range = TileRange::covering(Rect::new((-half, 0.0), (0.0, half)), 1);

        assert_eq!((range.x0, range.x1, range.y0, range.y1), (0, 0, 0, 0));
    }
}
