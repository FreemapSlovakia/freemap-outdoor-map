# Freemap Outdoor Map

Reimplementation of https://github.com/FreemapSlovakia/freemap-mapnik in Rust.

## Why?

- [Mapnik](https://github.com/mapnik/mapnik/) is no longer actively developed, except for keeping it building with recent toolchains.
- Full control over rendering
- Much lower resource usage (CPU, memory)

## Technical details

- Uses PostGIS for data
- Uses Cairo for rendering
- Uses GDAL to read GeoTIFFs

## Create database

Setup DB environment variables. We will use them later at other places too:

```sh
export PGDATABASE=...
export PGPASSWORD=...
export PGUSER=...
```

Create new postgres database and initialize it as DB superuser with [initial.sql](./sql/initial.sql):

```sh
sudo -u postgres psql < sql/initial.sql
```

## Land polygons (coastlines)

Coastlines do not come from OSM via imposm — `mapping.yaml` has no `natural=coastline`.
They come from [osmdata.openstreetmap.de](https://osmdata.openstreetmap.de/)'s
pre-assembled land-polygons shapefile, rebuilt from the planet daily, which is already a
valid polygon set (the raw coastline ways are not). Re-import it with
[scripts/reimport-land-polygons.nu](./scripts/reimport-land-polygons.nu):

```sh
nu scripts/reimport-land-polygons.nu
```

It downloads and extracts the shapefile, loads it into `land_polygons_raw` with `ogr2ogr`,
then runs [sql/land-polygons.sql](./sql/land-polygons.sql) to derive the four per-zoom
tables the renderer reads (`land_z5_7`, `land_z8_10`, `land_z11_13`, `land_z14_plus` — see
`src/render/layers/sea.rs`). On fm5 this measured 9 s to download, 36 s to load and ~40 min
to rebuild — so budget ~45 min, ~3 GB of scratch space for the shapefile and ~7 GB free in
the tablespace. The download is resumable and the whole thing is safe to re-run.

**Rendering keeps serving throughout, and no restart is needed afterwards.** `land_polygons_raw`
is build input only, never queried at runtime, and the SQL builds `land_z*_new` and swaps all
four in by rename in one short transaction at the end — so the `ACCESS EXCLUSIVE` lock lasts
milliseconds instead of the tens of minutes an in-place `DROP`/`CREATE` would hold it for.
The cost is holding both generations of the tables (~3 GB extra) until the swap. If only the
swap fails (it uses a 5 s `lock_timeout` rather than queueing behind a slow reader), the built
`land_z*_new` tables survive — re-run with `--sql-only`, or apply the swap block by hand.

On a host where the database roles use peer authentication and the tables are owned by another
unix user, run the script as yourself and let `--db-user` hand `psql` and `ogr2ogr` over via
`sudo`; the SQL goes in on stdin, so only the shapefile has to be readable by that user. On fm5:

```sh
scp scripts/reimport-land-polygons.nu sql/land-polygons.sql fm5:land-polygons-reimport/

ssh fm5 '~/.cargo/bin/nu land-polygons-reimport/reimport-land-polygons.nu \
           --db-user freemap --database freemap \
           --sql land-polygons-reimport/land-polygons.sql'
```

## Peak isolations

TBD

Legacy manual: https://github.com/FreemapSlovakia/freemap-mapnik/blob/develop/doc/PEAK_ISOLATION.md

## Contours and shaded relief

~~Legacy manual: https://github.com/FreemapSlovakia/freemap-mapnik/blob/develop/doc/SHADING_AND_CONTOURS.md~~

Run [scripts/shading.nu](./scripts/shading.nu) to produce `shading.tif`. Adjust `ZOOM`, `PARALLEL`, and the whitebox_tools parameters at the top of the script.

```sh
nu scripts/shading.nu
```

The script is resumable — re-running it skips already completed tiles.

### GDAL with JPEG-XL-in-GeoTIFF

The merge step uses `-co COMPRESS=JXL`, and this binary reads the resulting `shading.tif` at runtime. Both require GDAL linked against a libtiff that has libjxl support.

Check the system GDAL:

```sh
gdalinfo --format GTiff | grep -i jxl
```

If JXL doesn't appear there, the system GDAL can't do it. As of Debian trixie/forky, `libgdal38` links libjxl (so the standalone `.jxl` driver works), but `libtiff6` does not — so `COMPRESS=JXL` inside a GeoTIFF is unavailable. Install GDAL via mamba/miniforge instead:

```sh
mamba create -n geo -c conda-forge gdal libtiff
mamba activate geo
gdalinfo --format GTiff | grep -i jxl   # should print "JXL"
```

For `cargo build` to link against this GDAL, put a `.cargo/config.toml` at the repo root pointing at the env (adjust the path to your miniforge install). `target-cpu=native` builds for the instruction set of the machine doing the build, so the binary may not run on an older CPU:

```toml
[build]
rustflags = [
  "-C", "target-cpu=native",
  "-C", "link-arg=-Wl,-rpath,/home/<you>/miniforge3/envs/geo/lib",
]

[env]
PKG_CONFIG_PATH = "/home/<you>/miniforge3/envs/geo/lib/pkgconfig"
```

For `scripts/shading.nu`, invoke `gdal_translate`/`gdaladdo` from the env (e.g. `mamba activate geo` before running, or hard-code `~/miniforge3/envs/geo/bin/...` paths).

## Country labels

Import hand-crafted country labels:

```sh
psql < sql/country-names.sql
```

## Geonames

Mountain range and geomorphological unit labels come from OSM `boundary=geomorphological-unit`,
`region:type=mountain_area` and `natural=mountain_range|plateau|plain|massif|hills` features. [scripts/geonames.py](./scripts/geonames.py) derives a
label line from each area's skeleton, keeps ranges mapped as lines as drawn, and gives every
label a `minzoom`/`maxzoom`: a unit hands over to the units nested in it once its line grows
longer than 600 px, so a unit and its parent never show together. It needs Python with
shapely ≥ 2.1, networkx and numpy (`python3-shapely python3-networkx` on Debian).

```sh
osmium tags-filter -o geonames.osm.pbf europe-latest.osm.pbf r/boundary=geomorphological-unit \
  wr/natural=mountain_range,plateau,plain,massif,hills wr/region:type=mountain_area
osmium export -f geojsonseq --geometry-types=linestring,polygon -a type,id geonames.osm.pbf -o geonames.geojsonseq
python3 scripts/geonames.py geonames.geojsonseq geonames.geojson limit-europe.geojson

psql -c 'DROP TABLE IF EXISTS geonames CASCADE'
ogr2ogr -f PostgreSQL PG: geonames.geojson -nln geonames -nlt LINESTRING -t_srs EPSG:3857 \
  -lco GEOMETRY_NAME=geometry -lco FID=ogc_fid
psql < sql/geonames.sql
```

## Country borders

Geofabrik extracts don't contain complete borders for the countries we need. Therefore, we import all country borders from `planet.osm.pbf`:

```sh
# fast-download planet file (use wget if you are poor)
aria2c -x 16 https://planet.osm.org/pbf/planet-latest.osm.pbf

# extract country boundaries
osmium tags-filter -t -o admin_level_2_with_refs.osm.pbf planet-251215.osm.pbf r/admin_level=2
osmium tags-filter -o boundary_admin_level_2_with_refs.osm.pbf admin_level_2_with_refs.osm.pbf r/boundary=administrative
osmium tags-filter -R -i -o boundary_admin_level_not2_with_garbage.osm.pbf boundary_admin_level_2_with_refs.osm.pbf r/admin_level=2
osmium cat -t relation -o boundary_admin_level_not2.osm.pbf boundary_admin_level_not2_with_garbage.osm.pbf
osmium removeid -I boundary_admin_level_not2.osm.pbf -o country_borders_with_garbage.osm.pbf boundary_admin_level_2_with_refs.osm.pbf
osmium tags-filter -o country_borders.osm.pbf country_borders_with_garbage.osm.pbf r/admin_level=2

# import country boundaries
imposm import -connection postgis: -mapping borders.yaml -read countries.osm.pbf -write -overwritecache
imposm import -connection postgis: -mapping borders.yaml -deployproduction
```

## Country polygons

Needed only for `--place-type-overrides` (`MAPRENDER_PLACE_TYPE_OVERRIDES`), which decides
per country how a `place=*` type is labelled. The polygons are built from the country
borders imported above, so no extra download is needed — but that import must have
deployed both of its tables, `osm_country_members` (the border ways) and
`osm_country_relations` (their ISO 3166-1 codes):

```sh
psql < sql/countries.sql
```

[countries.sql](./sql/countries.sql) polygonizes each relation's border ways, cuts out
enclaves (Lesotho, San Marino, …), tags every polygon with the relation's lowercase
ISO 3166-1 code and subdivides them — the renderer does a point-in-polygon lookup per
place label, and whole-country polygons would make it slow. It takes about half a minute
and results in ~50 000 polygons for ~215 countries. Re-run it after re-importing borders.

## Place labels

`place=*` is tagged at very different granularities per country, so one zoom ladder makes
some countries far busier than others. [doc/place-labels.md](./doc/place-labels.md) explains
the `MAPRENDER_PLACE_TYPE_OVERRIDES` rule syntax, how to measure a country before writing a
rule, and what the measurements said — with the per-country data in
[doc/place-density.csv](./doc/place-density.csv).

## Importing OSM data

⚠️ You must use [Imposm with improvements](https://github.com/FreemapSlovakia/imposm3).

Import OSM data:

```sh
imposm import \
  -connection postgis: \
  -mapping mapping.yaml \
  -read europe-latest.osm.pbf \
  -diff \
  -write \
  -cachedir ./cache \
  -diffdir ./diff \
  -overwritecache \
  -limitto limit-europe.geojson \
  -limittocachebuffer 10000 \
  -optimize
```

\* includes arguments that enable (eg minutely) updates

Deploy the import:

```sh
imposm import \
  -connection postgis: \
  -mapping mapping.yaml \
  -deployproduction
```

Now import [additional.sql](./sql/additional.sql):

```sh
psql < sql/additional.sql
```

## Fonts

The renderer loads every font in `MAPRENDER_FONTS_PATH` (`--fonts-path`) and consults no system fonts. Point it at a copy of [fonts/](./fonts): labels are set in PT Sans, Greek ones in Noto Sans. A missing family produces no error, only fallback glyphs.

## Running

Install Rust and build+install the app:

```sh
cargo install --path .
```

Configure environment variables or pass configuration as commandline arguments to `freemap-outdoor-map`. Run `freemap-outdoor-map --help` for details.

For environment variables you can use `.env` file. See [.env.sample](./.env.sample).

## Nginx

For production it is advisable to use a proxy server.
For Nginx you can find configuration in [outdoor.tiles.freemap.sk](./etc/nginx/sites-available/outdoor.tiles.freemap.sk).

It proxies tiles rather than serving them off disk with `try_files`, and runs with
`MAPRENDER_SERVE_CACHED=true`. The renderer is the only thing that can read a tile's
attribution out of its extended attribute, so a tile served past it arrives without its
`X-Attribution` (see [Attribution](#attribution)) — and with `serve_cached` the renderer
handles the cache hit and the miss in one place, so the proxy needs no `try_files`
fallback and no `?rerender` special case. The cost is that a cache hit goes through the
renderer's read instead of `sendfile`.

`Server-Timing`'s `src` metric says which of the two a response was, so cache behaviour is
still visible from `curl -I` — and now from the browser too.

### Premium zooms

Zooms 19+ of the base map, `/kst/` and the `/o/` overlays pass an `auth_request` to
`/_tile-auth`, which decides by `$tile_gate`:

- **A browser on another site** is refused, whatever it carries. It is told by
  `Sec-Fetch-Site: cross-site`, which a page can neither drop nor forge, unless its `Referer`
  is a Freemap page — `www.freemap.eu` is cross-site to these tiles.
- **The Freemap web app without a token** gets the free quarter, `(x + 2y) % 4 == 0`, which
  the app shows non-premium users; the residue is matched on the last digits of x and y.
- **A token** — `?token=` or `Authorization: Bearer`, an app token or the web app's session —
  goes to the API's `/auth/check?scope=tiles:outdoor&premium=1`; answers are cached for a
  minute per token in `/run/nginx-outdoor-tile-auth` — tmpfs, as a cache file holds the
  token in plain text.
- **Trusted clients** pass without a token: the API's offline-map exporter on fm6, the
  Freemap Android app (`flutter_map`) and JOSM, by its user agent.
- **Anything else** (a non-browser without a token) is refused.

A refused tile is a 401 or 403 for the web app, which handles it. Anyone else gets an image
with 200, since apps such as JOSM show nothing for an error:
[premium-zoom.png](./etc/nginx/premium-zoom.png) (contact us) for another site,
[premium-zoom-token.png](./etc/nginx/premium-zoom-token.png) (add an app token) for an app. They are deployed as `/var/www/outdoor-premium-zoom.png` and
`/var/www/outdoor-premium-zoom-token.png`. `token=` is masked in the access log.

## Systemd service

In production, freemap-outdoor-map should run as a system service.
You can use [freemap-outdoor-map.service](./etc/system/systemd/freemap-outdoor-map.service) systemd unit file.
For Imposm3 see [imposm.service](./etc/system/systemd/imposm.service).

## API

### TMS

"TMS" URL template:

`http://localhost:3050/{zoom}/{x}/{y}@{scale}x`

### Map export

Request:

<details>
<summary>POST /export</summary>

```http
POST /export
Content-Type: application/json

{
  "bbox": [
    20.973758697509766,
    48.749454680489244,
    21.086025238037113,
    48.81325072203008
  ],
  "zoom": 14,
  "format": "jpeg",
  "scale": 3.125,
  "features": {
    "shading": true,
    "contours": true,
    "hikingTrails": true,
    "bicycleTrails": true,
    "skiTrails": true,
    "horseTrails": true,
    "featureCollection": {
      "type": "FeatureCollection",
      "features": [
        {
          "type": "Feature",
          "properties": {
            "name": "Yay!",
            "color": "#1100ff",
            "width": 4
          },
          "geometry": {
            "type": "LineString",
            "coordinates": [
              [
                21.031780242919922,
                48.77615934438715
              ],
              [
                21.043024063110355,
                48.7859437268498
              ]
            ]
          }
        }
      ]
    }
  }
}

```

</details>
<br>
Response:

```http
200 OK
Content-Type: aplication/json

{"token":"6f41b0ebf3bef99cad07c1041fac3339"}
```

**Waiting for export:**

Request:

```http
HEAD /export?token=6f41b0ebf3bef99cad07c1041fac3339
```

Responds with 200 OK if ready or times out if still exporting.

**Downloading export:**

```http
GET /export?token=6f41b0ebf3bef99cad07c1041fac3339
```

**Deleting export:**

```http
DELETE /export?token=6f41b0ebf3bef99cad07c1041fac3339
```

A client that has taken its file deletes the job. A finished job that nobody deletes is
dropped along with its temporary file `--export-retention-secs`
(`MAPRENDER_EXPORT_RETENTION_SECS`, 900 by default) after it finished.

### Landcover polygons

```http
GET /landcover?bbox=19.9,49.1,20.3,49.3&tolerance=10&minArea=2000
```

The sea, landcover and water area polygons in a box as a GeoJSON `FeatureCollection`, for
colouring a terrain model by landcover. Gzipped when the client accepts it.

- `bbox`: `minLon,minLat,maxLon,maxLat` in WGS84, at most 100 km a side.
- `tolerance`: the grid, in ground metres (at least 1), every vertex is snapped to; the box
  may be at most 10 000 of them across. One grid for all polygons keeps a shared edge shared, so neighbours
  stay glued. The results may be invalid (self-touching, overlapping rings): fill them even-odd.
- `minArea` (optional): polygon parts and holes smaller than this, in ground square metres,
  are dropped.

Polygons are clipped to the box and come in the order the map paints them, so later ones go
on top: the sea, the landcovers, then the water areas. Each feature carries `layer` (`sea`,
`landcover` or `water`), `type` (the landcover type the map's paints are keyed by, a
wetland's own kind included, or the water area's tag value) and `intermittent: true` on an
intermittent or seasonal water area. Only landcover types the map fills are included.

### WMTS

Endpoint: `/service`

### Attribution

Every cached tile keeps the datasets that contributed a pixel to it in a `user.attribution`
extended attribute on its file: beside the image bytes, so no client ever sees it, but on
the same inode, so it goes wherever the file goes and is deleted with it. A tile is written
to a temporary file with its attribute and renamed into place, so a reader gets either the
old tile and codes or the new ones, never a mix.

The cache filesystem needs user xattrs (ext4 and xfs have them), and a copy of the cache
needs `rsync -X` to keep them. A tile without the attribute is served with its codes
unknown.

The API names a dataset by a namespaced code — `osm`, `shading:<key>`, `contours:<key>`,
where `<key>` is a `--hillshading-hierarchy` country or `_` for a global
fallback source. Codes are namespaced because a region's shading and its contours can come
from different sources under different licences.

The stored payload is the same list with the namespace shortened to one character, so it
stays small on every cached tile: 9 bytes for a tile inside Slovakia, 31 for the nine
sources of a tile on a triple border. The keys go in verbatim — they are the configuration's
own identifiers, so there is no second numbering that could drift from the tiles already on
disk, and they cannot contain the separator because `--hillshading-hierarchy` splits on
`,` itself.

Codes are sorted by their long form, so the namespaces group and a given set of sources
always encodes to the same bytes:

```
csk,o,ssk                        →  contours:sk, osm, shading:sk
c_,cat,ccz,csk,o,s_,sat,scz,ssk  →  osm and eight terrain sources
```

Read `sat` as `s` + `at` (Austrian shading), not as a word — every code is one namespace
character followed by the key.

Which datasets a tile credits is decided from the resampled masks and shading surfaces the
render itself used, in the same coordinate space as the pixels being credited: three pixels
of Czech shading inside Slovakia are three bits of the `cz` mask, and both sources are
credited. Two things it does not see, both of which can only over-credit: the dry-land clip
the whole layer is drawn under, so a dataset whose only pixels on a tile fall on water is
still named; and whether a contour line really falls inside the region a country's contours
may draw in, rather than just that the region and the rows both exist.

**On the wire**, a tile response that knows its codes carries them in a header:

```http
X-Attribution: csk,o,ssk
Access-Control-Expose-Headers: X-Attribution
```

Split it on commas, like the export's header of the same name. It is present on a fresh
render, on a cache hit, on the `304` of a revalidated tile, and on the out-of-coverage gray
tile, where it is empty — "nothing to credit" rather than "unknown". A cached tile without
its attribute gets no header at all, which a client should read as "widen the credit".
Reading it takes a `fetch` — response headers are out of reach of an `<img>` — and
cross-origin that `fetch` needs both `Access-Control-Allow-Origin`, which the sample nginx
grants only to an allowlist of origins, and `Access-Control-Expose-Headers`, without which
`headers.get()` is `null` with no error anywhere.

Separately, every tile response says where its body came from:

```http
Server-Timing: src;desc="cache"
Timing-Allow-Origin: *
```

`src` is `cache`, `render` or `outside-coverage`. It is what a page can read off an `<img>`,
through `PerformanceResourceTiming.serverTiming`, and without `Timing-Allow-Origin` a
cross-origin page gets an empty `serverTiming` and no error anywhere.

The extended attribute is storage — what a cached tile carries its codes in between
renders. The headers are delivery.

**Code dictionary:**

```http
GET /licenses
```

Resolves each code to the sources behind it — a list, because one dataset can be several
models (Belgium's relief is two):

```json
{
  "osm": [{ "title": "© OpenStreetMap contributors", "url": "https://osm.org/copyright" }],
  "shading:sk": [{ "title": "DMR 5.0: ÚGKK SR", "url": "…" }],
  "contours:sk": [{ "title": "DMR 5.0: ÚGKK SR", "url": "…" }]
}
```

A browser opening it gets the same as an HTML page, by `Accept`.

`osm` is built in. Everything else comes from each dataset's own `attribution.json`, next to
its `final.tif` under `--hillshading-base-path`:

```json
{
  "covers": ["shading", "contours"],
  "sources": [{ "title": "DMR 5.0: ÚGKK SR", "url": "https://…" }]
}
```

The licence belongs with the data: the script that downloads a DEM knows its terms, adding
a dataset is creating its directory, and deleting one takes its licence with it — there is
no central list to drift. `covers` says which namespaces these sources answer for, and
defaults to `["shading"]` alone: contours normally come from this very DEM, but a region
that took them from elsewhere must not silently credit this dataset for them. Leaving a code
unresolved is the lesser error, and the server names it at startup either way:

```
attribution: nothing resolves contours:pl — add "contours" to `covers` in the pl dataset's
             attribution.json, or list the code in --licenses
```

[scripts/write-dtm-attribution.nu](./scripts/write-dtm-attribution.nu) writes these files
for every dataset present, and names any it has no entry for:

```sh
nu scripts/write-dtm-attribution.nu /fm/data2/hillshading
```

`--licenses` (`MAPRENDER_LICENSES`) is optional on top: a JSON file of the same
`code -> sources` shape that replaces whatever a dataset said, for a code with no dataset
directory or a correction that should not touch the data volume.

Titles are not localized — they are the rights-holder's own attribution string and the
licence's name — so one `ETag` covers the document for every client. It is served with
`Cache-Control: no-cache`, so a client revalidates and a newly added dataset never leaves it
holding a code it cannot resolve.

**Export attribution:** an export's codes come back on the poll the client already makes, in
the `X-Attribution` response header of `HEAD /export` and `GET /export` — the same short
spelling as the tile header, `o,ssk,csk`.

**The burnt-in attribution line** is composed here, not sent. Only the finished render knows
which datasets contributed a pixel, so a client that composed the text would be guessing from
the countries in view — which is the approximation this whole mechanism replaces. Ask for the
line with `decorations.attribution`, and put under it only what this renderer cannot arrive
at. Its own credit and the datasets it used are its to add.

```jsonc
"decorations": {
  "scaleBar": true,
  "northArrow": "S",            // localized letter, omitted to skip the arrow
  "logo": "sk",                 // "sk" or "eu": the portal's logo, top left; omitted to skip it
  "attribution": {              // omitted to skip the line
    // Whatever the exported features earn: the renderer is handed the route as
    // plain geometry, so nothing tells it which router drew one.
    "extra": ["OSRM / FOSSGIS e. V."],
    // Titles the client words itself, by code, replacing `/licenses`'. `map` is
    // this renderer's own credit — not a dataset, but addressable the same way,
    // so a portal serving this map under its own name can say so; it defaults
    // to "© Freemap Slovakia". Of the datasets only OpenStreetMap's title is
    // translated — the rest are rights-holders' own strings, the same in every
    // language.
    "titles": {
      "map": "© Freemap Slovakia",
      "osm": "© prispievatelia OpenStreetMap"
    }
  }
}
```

Only `map` and `osm` are reworded: every other title is a rights-holder's own name, and a
code can carry several of them. At most 32 entries of at most 200 bytes are accepted in
`extra` and in `titles`; more is a 400.

It reads: this map, then `extra` in the order given, then the datasets — OpenStreetMap, the
ones that answered for somewhere alphabetically, and the global models that filled the rest
last. The web client lists the same credits in nearly that order — it collates titles by the
reader's locale, where this line folds an accent onto its base letter — so the two read side
by side. A code the dictionary cannot name is left out of the drawn line rather than shown raw;
the `X-Attribution` header still reports it, and the startup warnings say what to fix.

**The legend panel** is drawn beside the map, widening the image, in columns as tall as the
map. It lists the legend items whose features the render fetched inside the image, so a POI
that lost its place to a collision is still listed. The renderer holds no words of its own: the
client sends a label for every item it may need, keyed as `/legend` names them, and an item
without one is left out, as is a section without a heading. A sample is labelled with the
shortest name of a feature of its kind in the image that fits on one line, with a POI's
elevation; a route sample with the refs of its kind's routes in the sample's red. Where there
is none, the sample is left unlabelled.

```jsonc
"decorations": {
  "legend": {                   // omitted to skip the panel
    "title": "Legenda",
    "categories": { "water": "Voda", … },   // section headings by category
    "items": { "poi_spring": "Prameň", … }  // labels by legend item id
  }
}
```

The panel is never wider or taller than the map; items that do not fit are left out, and a map
too narrow for one column gets no panel. The export's pixel limit counts the image as twice the
map's width when a legend is asked for, and for WebP also keeps a side within libwebp's 16383
px. At most 4000 items and 64 categories, each at most 200 bytes, are accepted; more is a 400.

**A raster background** is drawn beneath everything the renderer draws: an orthophoto or a
shading under the map, its overlays or nothing but the custom layer.

```jsonc
"features": {
  "background": {
    "url": "https://ortofoto.tiles.freemap.sk/{z}/{x}/{y}.jpg",  // XYZ template
    "maxZoom": 20,              // its highest native zoom; scaled up past it
    // its server's dictionary for the codes its tiles send in `X-Attribution`;
    // omitted, the client credits the raster in `decorations.attribution.extra`
    "licensesUrl": "https://terrain.tiles.freemap.sk/licenses"
  },
  "baseMap": false,
  "layers": ["hikingTrails", "contours"]
}
```

- With `"baseMap": false`, `layers` may also name `groundCover` and `buildings`, the parts
  of the base map `omit` takes away beside it.
- Every URL must be on a host in `--export-background-hosts`
  (`MAPRENDER_EXPORT_BACKGROUND_HOSTS`, `tiles.freemap.sk` and its subdomains by default);
  anything else is a 400, as the renderer fetches them itself.
- The tile zoom gives the output its own pixel density (`zoom + log2(scale)`), capped at
  `maxZoom`. A 404 tile is left transparent; any other failure fails the export with 502.
- Over a background an overlay may be JPEG or PDF too: where the raster has no tiles, the
  image is white.
- The resolved titles join the burnt-in line among the datasets. The raw codes come back in
  `X-Background-Attribution` on `HEAD`/`GET /export`, for the client to resolve against the
  same dictionary; the header is absent for an export without a background.
- The export's `Authorization` goes with every tile request, so the tile servers' premium
  zooms stay theirs to grant: a tile refused for want of premium fails the export with 502.

**Premium zooms.** With `--export-auth-url` (`MAPRENDER_EXPORT_AUTH_URL`) set, an export at
`--export-premium-from-zoom` (19 by default) or above is a 403 `{"error":"premium_required"}`
unless that URL answers its `Authorization` with a 2xx — in production
`https://backend.freemap.sk/auth/check?scope=tiles:outdoor&premium=1`, as the tiles' gate.
Unset, every zoom is free.

## Notes

Buffer polygon for imposm:

```sh
ogr2ogr -f GeoJSON limit-europe-buffered.geojson limit-europe.geojson \
  -dialect sqlite \
  -sql "WITH P AS (SELECT BufferOptions_SetJoinStyle('MITRE') AS a, BufferOptions_SetMitreLimit(5.0) AS b) SELECT ST_Transform(ST_Buffer(ST_Transform(geometry, 3857), 10000), 4326) AS geometry, * FROM \"limit-europe\", P"
```
