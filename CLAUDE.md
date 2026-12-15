# Working on this repo

`README.md` covers the database, imports, nginx, systemd and the HTTP API —
**read it before grepping `src/`**. The TMS template is there
(`/{zoom}/{x}/{y}@{scale}x`), as are the contour and shading basics. What
follows is only what the README does not say.

## Adding a country's shading and contours

Per country, in order: a DTM, `scripts/shading-<cc>.nu`,
`scripts/contours-<cc>.nu`, fm5, then fm6. Copy the nearest existing pair of
configs rather than writing one from scratch; `scripts/lib/shading.nu` documents
every config key in its header.

`shading run` writes three things the later steps need:

- `tiles/` — per-window RGBA, merged into `out_tif` (EPSG:3857, z13 pixel
  19.109 m, full overview pyramid)
- `smooth2m/` — the downsampled DEM **the contour run reads**. Contours must come
  from here, not from the DTM: these are already void-filled by `fill_md` and
  have their collars cropped, so contours and hillshade describe one surface.
- `failed/` — must stay empty. `run` refuses to merge on any later run if a
  window landed here, and the pipeline then cannot finish without intervention.

`nodata` in a shading config is only the value stamped on the contour DEM. The
library deliberately does not stamp it on `smooth2m`, so the contour config must
declare whatever the tiles really carry — `nan` for a GDAL float source.

A `pinned` grid origin must never move: window ids are relative to it, so
lowering it renames every finished tile and a resumable run treats thousands of
done tiles as pending.

## fm5 (tile rendering, public)

`ssh fm5` as `martin`: in the `freemap` group, has sudo. Note
`/home/freemap/X/active` is a symlink to `../X1`, so it resolves outside `X/`.

Service `freemap-outdoor-map.service`, runs as `freemap`, config in
**`/etc/freemap-outdoor-map.env`** (not a repo `.env`). Port 4000. Back the file
up before editing it.

- `MAPRENDER_HILLSHADING_BASE_PATH=/fm/data2/hillshading`, one dir per country
  holding `final.tif` + `attribution.json`. Writable as `martin`.
- `MAPRENDER_HILLSHADING_HIERARCHY` is a comma list ordered **best first**: where
  datasets overlap, the earlier one wins, for shading and contours alike. Rank by
  source resolution (the `final.tif` pixel size); a 15 m source goes last.
- Every hierarchy country also turns on its contours from `contours_<cc>`; the
  renderer refuses to start if that table or its GiST index is missing.
- `"feature_lines": true` in a dataset's `attribution.json` masks cliffs and
  embankments under its shading. Only for shading detailed enough to convey
  them on its own. **15 m is not** — leave GEM-15 countries without it.
- `MAPRENDER_TILE_VARIANTS` defines the routes. The main variant's path is `/`,
  so its tiles are `/{z}/{x}/{y}`; caches live in `/fm/data4/X-tiles/<variant>/`.

At boot the renderer logs only the feature-line countries (`Feature lines masked
by: …`), not the hierarchy. Verify a deploy by requesting a tile and reading
`x-attribution`: `cba,o,sba` is contours+OSM+shading for `ba`.

### Contour tables

Build the table locally with `splitter-rs`, move it as a dump — ~5x less to
transfer than the GPKG, and re-splitting on fm5 gains nothing. Two traps:

- **`pg_dump --no-tablespaces`.** Local contour tables sit in an `osm_ext`
  tablespace that fm5 has no equivalent of, and the restore aborts on it.
- **`pg_restore -t` does not restore indexes.** Create the GiST index by hand
  afterwards or every contour query full-scans hundreds of MB:
  `CREATE INDEX contours_<cc>_wkb_geometry_geom_idx ON public.contours_<cc> USING gist (wkb_geometry)`

Restore as `sudo -u postgres` (peer auth) into database `freemap`, then
`ALTER TABLE … OWNER TO freemap` — the renderer connects as `freemap`. Target
schema is `height_m smallint, wkb_geometry`.

### Flushing the tile cache

Write `zoom/x/y` lines, one per tile, to
`$MAPRENDER_EXPIRES_BASE_PATH/YYYYMMDD/HHMMSS.mmm.tiles` as `freemap`; on fm5
that is `/home/freemap/X/active/expires`. Build the list locally from a lon/lat
bbox:

```sh
python3 -c '
import math
W, S, E, N = 19.2, 34.7, 29.8, 41.85  # Greece, ~10 km buffer
def t(lon, lat, z=8):
    n = 2**z
    return int((lon + 180) / 360 * n), int((1 - math.asinh(math.tan(math.radians(lat))) / math.pi) / 2 * n)
(x0, y0), (x1, y1) = t(W, N), t(E, S)
for x in range(x0, x1 + 1):
    for y in range(y0, y1 + 1):
        print(f"8/{x}/{y}")' > cover.tiles
```

Then copy it to fm5 and, as `freemap`, write it outside `expires/` and `mv` it
into `expires/YYYYMMDD/`. The watcher reads dotfiles too, so staging inside
`expires/` hands it a half-written file. Use the country's real bbox, not a
3035 raster's extent reprojected: the rotated grid's bounding box spills far
into the neighbours.

- The directory is `YYYYMMDD` with **no dashes**. A wrong name is consumed and
  purges nothing.
- `MAPRENDER_INVALIDATE_MIN_ZOOM=8`, so a z8 cover is enough; it cascades.
- One file invalidates every variant, `main` and `kst` alike.
- The renderer **deletes the file after processing**, so the file disappearing is
  success, not failure. Confirm in the journal (`sudo journalctl -u
  freemap-outdoor-map`, `Processing …`) and by counting what is left under
  `/fm/data4/X-tiles/<variant>/13/<x>/<y>…` in the z13 box.

## fm6 (elevation API, terrain, dem-pyramid)

Registry lives in `/home/martin/fm/elevation-sources` — see its README. Edit it
**on the workstation**, commit, push, then `git pull` on fm6; fm6's checkout
blocks dem-pyramid CI if it is dirty or behind, and it cannot push.

Priority is the directory number, lower wins: 010–260 national, 280–390 Sonny,
410+ GEM-15, 990+ GEDTM30 fallbacks.

`source.tif` points at the DTM (`/fm/storage2/dtm/<cc>/`), `mercator.tif` at the
terrain build (`/fm/storage1/terrain/<cc>.tif`). Build the latter with
`/fm/storage2/terrain/build-source.sh OUT SRC SRS CT_FILE ZOOM [W S E N]`.

`CT_FILE` is mandatory and holds a PROJ pipeline, one per source CRS
(`ct_<cc>.txt` or `ct_<epsg>.txt`). **A northing-first CRS needs a leading
`+proj=axisswap +order=2,1`** — `projinfo -s EPSG:x -t EPSG:3857 -o PROJ
--single-line` emits it, and `ct_ee.txt` and `ct_3035.txt` both rely on it.
Sanity-check a build by converting its reported 3857 extent to lon/lat and
seeing that it brackets the country.

After a registry change: `bash bin/index.sh` in `/fm/storage2/dem/build`, then
restart `terrain`, `terrain-tiles` and `freemap`. **`terrain` takes about 45 s
to bind after a restart** — it reports active long before it listens on 3100, so
a health check straight after the restart fails misleadingly. `terrain-tiles` does log its
sources at boot (`source <id> at z<n>`), and serves `/hillshade/{z}/{x}/{y}`,
`/elevation/{z}/{x}/{y}` and `/licenses`.

## Deploy checklist for one country

Everything up to step 6 is additive and invisible; 6 and 8 are what users see.

1. DTM: `/mnt/osm/gem15/build-gem15.sh <cc>` then
   `scripts/fill-voids-from-glo30.py`. Check the max against the country's true
   summit before going further.
2. `nu scripts/shading-<cc>.nu` — mosaic, `smooth2m/`, empty `failed/`.
3. `nu scripts/contours-<cc>.nu` — GPKG, feature count, extent matching the DTM.
4. fm5 shading: `final.tif` + `attribution.json` into
   `/fm/data2/hillshading/<cc>/`. Write to `.part` and rename.
5. fm5 contours: `splitter-rs` locally → `pg_dump -Fc --no-tablespaces` →
   restore on fm5 → **create the GiST index** → `ALTER TABLE … OWNER TO freemap`.
   Verify rows, owner, index.
6. fm5 config: back up `/etc/freemap-outdoor-map.env`, insert `<cc>` into
   `MAPRENDER_HILLSHADING_HIERARCHY` after every finer source and before every
   coarser one. Restart `freemap-outdoor-map.service`; it refuses to start if
   step 5 is incomplete.
7. Verify: request a tile, expect `c<cc>,o,s<cc>` in `x-attribution`, and a
   control tile in a neighbouring country unchanged.
8. Flush: z8 cover of the buffered extent into the expires directory. Confirm
   by counting what is left in the exact z13 box — it should reach zero.
9. fm6: stage the DTM to `/fm/storage2/dtm/<cc>/`, build
   `/fm/storage1/terrain/<cc>.tif`, add the registry entry, **commit and push on
   the workstation**, `git pull` on fm6, `bash bin/index.sh`, restart `terrain`,
   `terrain-tiles`, `freemap`.
10. Verify fm6: `source <id> at z13` in the terrain-tiles boot log, GEM-15 in
    `/licenses`, `terrain` `/health`, and an elevation query at a known summit.

## GEM-15 countries

`/mnt/osm/gem15/build-gem15.sh <cc> [buffer_km] [epsg]` fetches GEM-15 + GLO-30
clipped to a buffered country outline, then
`scripts/fill-voids-from-glo30.py` fills the voids. `GEM15_ROOT`, `JOBS` and
`CACHE` are env knobs; intermediates are throwaway once the mosaic exists.

- **`warp` runs in a child shell under `xargs`, so every variable it reads must
  be exported** (`export G epsg LIM CACHE`), not just the function. An
  unexported `$G` silently becomes `/gdalwarp` and every cell reports `skip`.
- Everything is **EPSG:3035**, unlike the national grids elsewhere in this repo,
  because GEM-15 tiles are per-tile UTM and have no single CRS to inherit. LAEA
  is equal-area, not conformal, but the measured anisotropy is 0.07–0.48% across
  the Balkans — far under one 8-bit shading step. One `ct_3035.txt` serves all.
- Settled build: `zoom: 13`, `smooth: null` (the source is already 1 m
  predictions averaged to 15 m, so the filter only removed real relief),
  `step: 30000`, `fill_md: 5`, `dem_tr: 15`, contour `interval: 10`.
- Shared pinned grid origin for every 3035 country: `x0: 1500000, y0: 1000000`.
  It sits below the whole European extent so adding a country never renames a
  tile.
- A country's max should land within a few metres of a real summit, slightly
  **under** for a sharp peak, since a 15 m grid averages it down. Check which
  summit: the 10 km buffer reaches into neighbours, so Montenegro's max is an
  Albanian peak and Kosovo's is in the Sar range. Two countries sharing a
  massif resolving it to 0.1 m of each other is the strongest check available.
