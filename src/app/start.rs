use crate::app::{
    cli::Cli,
    server::{LicenseCatalog, ServerOptions, TileVariantOptions, start_server},
    tile_invalidation,
    tile_processing_worker::TileProcessingWorker,
    tile_processor::{TileProcessingConfig, VariantConfig},
    tile_variants::TileVariant,
};
use crate::render::{
    FALLBACK_KEY, FeatureLineMaskCountries, HillshadingHierarchy, RenderConfig, RenderWorkerPool,
    set_fonts_path, set_mapping_path,
};
use deadpool_postgres::Config;
use dotenvy::dotenv;
use geo::{Coord, Geometry, MapCoordsInPlace};
use geojson::GeoJson;
use proj::Proj;
use std::{
    cell::Cell,
    fs::File,
    io::BufReader,
    path::Path,
    sync::{Arc, Mutex},
    time::Duration,
};
#[cfg(unix)]
use tokio::signal::unix::{SignalKind, signal as unix_signal};
use tokio::sync::broadcast;

pub fn start() {
    dotenv().ok();

    tracy_client::Client::start();

    let cli = Cli::parse_checked();
    set_mapping_path(cli.mapping_path.clone());
    set_fonts_path(cli.fonts_path.clone());

    let tile_indexes = match open_tile_indexes(&cli) {
        Ok(indexes) => indexes,
        Err(err) => panic!("failed to open tile index: {err}"),
    };

    let tile_variants = match build_tile_variants(&cli, &tile_indexes) {
        Ok(config) => config,
        Err(err) => panic!("invalid tile route configuration: {err}"),
    };

    let licenses = {
        // Only what can actually be credited: the hierarchy's own datasets plus the
        // global fallback, for shading and contours alike.
        let keys: Vec<&str> = cli
            .hillshading_hierarchy
            .iter()
            .flat_map(|hierarchy| hierarchy.entries().iter().map(|entry| entry.country))
            .chain(cli.hillshading_hierarchy.is_some().then_some(FALLBACK_KEY))
            .collect();

        let (licenses, warnings) = LicenseCatalog::build(
            cli.hillshading_base_path.as_deref(),
            &keys,
            &keys,
            cli.licenses.as_deref(),
        );

        for warning in warnings {
            eprintln!("attribution: {warning}");
        }

        licenses
    };

    let tile_processing_variants = build_tile_processing_variants(&cli, &tile_indexes);

    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("tokio");

    let handle = rt.handle().clone();

    let db_pool = {
        let mut cfg = Config::new();
        cfg.url = Some(cli.database_url.clone());
        cfg.pool = Some(deadpool_postgres::PoolConfig {
            max_size: cli.pool_max_size as usize,
            ..Default::default()
        });
        cfg.create_pool(
            Some(deadpool_postgres::Runtime::Tokio1),
            tokio_postgres::NoTls,
        )
        .expect("build db pool")
    };

    let render_worker_pool = {
        let pool = db_pool.clone();

        if cli.pool_max_connection_age_secs > 0 {
            spawn_connection_recycler(
                &handle,
                pool.clone(),
                Duration::from_secs(cli.pool_max_connection_age_secs),
                (cli.pool_max_size as usize / 10).max(1),
            );
        }

        // Fail here rather than on every z12+ tile. A missing index fails too: it would
        // not error, only full-scan the table on every contour query.
        if let Some(hierarchy) = cli.hillshading_hierarchy.as_ref() {
            check_contour_tables(&rt, &pool, hierarchy);
        }

        // Fail here rather than on every z8+ tile: without the table the place query errors.
        if cli.place_type_overrides.is_some() {
            let pool = pool.clone();

            rt.block_on(async move {
                pool.get()
                    .await
                    .expect("db connection for countries check")
                    .query_one("SELECT count(*) FROM countries", &[])
                    .await
                    .expect(
                        "--place-type-overrides needs the `countries` table; build it with sql/countries.sql",
                    );
            });
        }

        let feature_line_mask_countries = cli
            .hillshading_base_path
            .as_deref()
            .zip(cli.hillshading_hierarchy.as_ref())
            .map(|(base, hierarchy)| feature_line_countries(base, hierarchy));

        let render_config = Arc::new(RenderConfig {
            svg_base_path: Arc::from(cli.svg_base_path),
            hillshading_base_path: cli.hillshading_base_path,
            hillshading_hierarchy: cli.hillshading_hierarchy,
            feature_line_mask_countries,
            hillshading_max_open_per_country: cli.hillshading_max_open_per_country,
            pool_stats_interval: Duration::from_secs(cli.pool_stats_interval_secs),
            place_type_overrides: cli.place_type_overrides.map(Arc::new),
        });

        Arc::new(RenderWorkerPool::new(
            pool,
            handle,
            cli.worker_count,
            render_config,
        ))
    };

    let mut tile_processing_worker = None;
    let mut tile_invalidation_watcher = None;

    if tile_processing_variants
        .iter()
        .any(|variant| variant.tile_cache_base_path.is_some())
    {
        let processing_config = TileProcessingConfig {
            variants: tile_processing_variants,
            invalidate_min_zoom: cli.invalidate_min_zoom,
        };

        println!("Starting tile processing worker");
        let worker = TileProcessingWorker::new(processing_config);
        tile_processing_worker = Some(worker.clone());

        if let Some(watch_base) = cli.expires_base_path.clone() {
            println!("Processing existing tile expiration files");
            tile_invalidation::process_existing_expiration_files(watch_base.as_ref(), &worker);

            println!("Starting tile invalidation watcher");
            tile_invalidation_watcher = Some(tile_invalidation::start_watcher(
                watch_base.as_ref(),
                worker,
            ));
        }
    } else if cli.expires_base_path.is_some() {
        eprintln!("imposm watcher disabled: missing --tile-cache-base-path");
    }

    let tile_processing_worker_for_server = tile_processing_worker.clone();

    let tile_processing_worker = Arc::new(Mutex::new(tile_processing_worker));
    let tile_invalidation_watcher = Arc::new(Mutex::new(tile_invalidation_watcher));

    let (shutdown_tx, _) = broadcast::channel(1);

    rt.spawn({
        let shutdown_tx_signal = shutdown_tx.clone();
        let tile_processing_worker = tile_processing_worker.clone();
        let tile_invalidation_watcher = tile_invalidation_watcher.clone();

        async move {
            shutdown_signal(shutdown_tx_signal).await;

            let result = tokio::task::spawn_blocking(move || {
                shutdown_tile_workers(&tile_invalidation_watcher, &tile_processing_worker);
            })
            .await;

            if let Err(err) = result {
                eprintln!("Error joining: {err}");
            }
        }
    });

    if let Err(err) = rt.block_on(start_server(
        render_worker_pool.clone(),
        db_pool,
        tile_processing_worker_for_server,
        shutdown_tx.subscribe(),
        ServerOptions {
            serve_cached: cli.serve_cached,
            min_zoom: cli.min_zoom,
            max_zoom: cli.max_zoom,
            allowed_scales: cli.allowed_scales,
            max_concurrent_connections: cli.max_concurrent_connections,
            host: cli.host,
            port: cli.port,
            cors: cli.cors,
            tile_variants,
            max_export_pixels: cli.max_export_pixels,
            max_parallel_exports: cli.max_parallel_exports,
            export_abandon_grace: Duration::from_secs(cli.export_abandon_grace_secs),
            export_retention: Duration::from_secs(cli.export_retention_secs),
            export_background_hosts: cli.export_background_hosts,
            export_auth_url: cli.export_auth_url,
            export_premium_from_zoom: cli.export_premium_from_zoom,
            licenses,
        },
    )) {
        eprintln!("Server stopped with error: {err}");
    }

    shutdown_tile_workers(&tile_invalidation_watcher, &tile_processing_worker);

    println!("Stopping render worker pool.");
    render_worker_pool.shutdown();
    println!("Render worker pool stopped.");
}

/// tokio-postgres never shrinks a connection's read buffer, so an idle pooled
/// connection keeps the memory of the largest result it ever received.
fn spawn_connection_recycler(
    handle: &tokio::runtime::Handle,
    pool: deadpool_postgres::Pool,
    max_age: Duration,
    per_tick: usize,
) {
    handle.spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_mins(1));

        loop {
            tick.tick().await;

            // Capped so connections opened together at startup are not all replaced at once.
            let mut budget = per_tick;

            let _ = pool.retain(|_, metrics| {
                if budget == 0 || metrics.age() < max_age {
                    return true;
                }

                budget -= 1;
                false
            });
        }
    });
}

/// Panics naming every hierarchy country, or the fallback, whose contour table is
/// missing or lacks the `GiST` index on `wkb_geometry`.
fn check_contour_tables(
    rt: &tokio::runtime::Runtime,
    pool: &deadpool_postgres::Pool,
    hierarchy: &HillshadingHierarchy,
) {
    let tables: Vec<String> = hierarchy
        .entries()
        .iter()
        .map(|entry| entry.contour_layer.to_owned())
        .chain(["contours_fallback".to_owned()])
        .collect();

    let problems: Vec<String> = rt.block_on(async {
        pool.get()
            .await
            .expect("db connection for contour tables check")
            .query(
                "SELECT t,
                    to_regclass(t) IS NOT NULL,
                    EXISTS (
                        SELECT 1 FROM pg_index i
                        JOIN pg_class c ON c.oid = i.indexrelid
                        JOIN pg_am am ON am.oid = c.relam
                        JOIN pg_attribute a ON a.attrelid = i.indrelid AND a.attnum = i.indkey[0]
                        WHERE i.indrelid = to_regclass(t) AND am.amname = 'gist'
                            AND a.attname = 'wkb_geometry' AND i.indisvalid AND i.indpred IS NULL
                    )
                FROM unnest($1::text[]) AS t",
                &[&tables],
            )
            .await
            .expect("contour tables check")
            .iter()
            .filter_map(|row| {
                let table: String = row.get(0);

                if !row.get::<_, bool>(1) {
                    Some(format!("{table} is missing"))
                } else if !row.get::<_, bool>(2) {
                    Some(format!("{table} has no GiST index on wkb_geometry"))
                } else {
                    None
                }
            })
            .collect()
    });

    assert!(problems.is_empty(), "contours: {}", problems.join("; "));
}

/// The hierarchy countries whose `attribution.json` sets `"feature_lines": true`: their
/// shading is detailed enough to show cliffs and embankments on its own.
fn feature_line_countries(
    base: &Path,
    hierarchy: &HillshadingHierarchy,
) -> FeatureLineMaskCountries {
    let countries: Vec<String> = hierarchy
        .entries()
        .iter()
        .filter(|entry| {
            // A missing or unreadable file is already reported by the licence catalogue.
            std::fs::read_to_string(base.join(entry.country).join("attribution.json"))
                .ok()
                .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
                .and_then(|json| json.get("feature_lines")?.as_bool())
                .unwrap_or(false)
        })
        .map(|entry| entry.country.to_owned())
        .collect();

    println!("Feature lines masked by: {}", countries.join(","));

    FeatureLineMaskCountries::new(countries)
}

fn build_tile_variants(
    cli: &Cli,
    indexes: &[Option<sled::Db>],
) -> Result<Vec<TileVariantOptions>, String> {
    cli.tile_variants
        .entries()
        .iter()
        .zip(indexes)
        .map(|(variant, index_db)| tile_variant_input_to_server_variant(variant, index_db.clone()))
        .collect()
}

/// One handle per variant, in the order the variants are configured. `sled::Db`
/// is reference-counted, so the clones the worker and the server hold are the
/// same database.
fn open_tile_indexes(cli: &Cli) -> Result<Vec<Option<sled::Db>>, sled::Error> {
    cli.tile_variants
        .entries()
        .iter()
        .map(|variant| variant.tile_index.as_ref().map(sled::open).transpose())
        .collect()
}

fn build_tile_processing_variants(cli: &Cli, indexes: &[Option<sled::Db>]) -> Vec<VariantConfig> {
    cli.tile_variants
        .entries()
        .iter()
        .zip(indexes)
        .map(|(variant, index_db)| VariantConfig {
            tile_cache_base_path: variant.tile_cache_base_path.clone(),
            index_db: index_db.clone(),
            ext: variant.format.extension(),
        })
        .collect()
}

fn tile_variant_input_to_server_variant(
    variant: &TileVariant,
    index_db: Option<sled::Db>,
) -> Result<TileVariantOptions, String> {
    let coverage_geometry =
        match variant.coverage_geojson.as_ref() {
            Some(path) => Some(load_geometry_from_geojson(path).map_err(|err| {
                format!("failed to load coverage geojson {}: {err}", path.display())
            })?),
            None => None,
        };

    Ok(TileVariantOptions {
        url_path: variant.url_path.clone(),
        tile_cache_base_path: variant.tile_cache_base_path.clone(),
        layers: variant.layers.clone(),
        format: variant.format,
        index_db,
        coverage_geometry,
    })
}

async fn shutdown_signal(shutdown_tx: broadcast::Sender<()>) {
    #[cfg(unix)]
    {
        let mut sigint = unix_signal(SignalKind::interrupt()).expect("install SIGINT handler");
        let mut sigterm = unix_signal(SignalKind::terminate()).expect("install SIGTERM handler");

        tokio::select! {
            _ = sigint.recv() => {},
            _ = sigterm.recv() => {},
        }

        if let Err(err) = shutdown_tx.send(()) {
            eprintln!("Error sending shutdown signal: {err}");
        }

        eprintln!("Graceful shutdown initiated. Press Ctrl+C again to force quit.");

        tokio::select! {
            _ = sigint.recv() => {},
            _ = sigterm.recv() => {},
        }

        eprintln!("Force quit.");
        std::process::exit(1);
    }

    #[cfg(not(unix))]
    {
        signal::ctrl_c().await.expect("install Ctrl+C handler");

        if let Err(err) = shutdown_tx.send(()) {
            eprintln!("Error sending shutdown signal: {err}");
        }

        eprintln!("Graceful shutdown initiated. Press Ctrl+C again to force quit.");

        signal::ctrl_c().await.expect("install Ctrl+C handler");
        eprintln!("Force quit.");
        std::process::exit(1);
    }
}

fn shutdown_tile_workers(
    tile_invalidation_watcher: &Arc<Mutex<Option<tile_invalidation::TileInvalidationWatcher>>>,
    tile_processing_worker: &Arc<Mutex<Option<TileProcessingWorker>>>,
) {
    let watcher = tile_invalidation_watcher
        .lock()
        .expect("mutex not poisoned")
        .take();
    let worker = tile_processing_worker
        .lock()
        .expect("mutex not poisoned")
        .take();

    if let Some(watcher) = watcher {
        println!("Stopping tile invalidation watcher.");
        watcher.shutdown();
        println!("Tile invalidation watcher stopped.");
    }

    if let Some(worker) = worker {
        println!("Stopping tile processing worker.");
        worker.shutdown();
        println!("Tile processing worker stopped.");
    }
}

pub fn load_geometry_from_geojson(path: &Path) -> Result<Geometry, String> {
    let file = File::open(path).map_err(|err| format!("open {}: {err}", path.display()))?;

    let reader = BufReader::new(file);

    let geojson: GeoJson = serde_json::from_reader(reader)
        .map_err(|err| format!("parse {}: {err}", path.display()))?;

    let mut geometry: Geometry = Geometry::try_from(geojson)
        .map_err(|err| format!("convert {} to geo geometry: {err}", path.display()))?;

    let proj = Proj::new_known_crs("EPSG:4326", "EPSG:3857", None)
        .map_err(|err| format!("failed to create 4326->3857 projection: {err}"))?;

    let failed = Cell::new(false);

    geometry.map_coords_in_place(|coord: Coord| {
        if let Ok((x, y)) = proj.convert((coord.x, coord.y)) {
            Coord { x, y }
        } else {
            failed.set(true);
            coord
        }
    });

    if failed.get() {
        Err("failed to project some coverage coordinates to EPSG:3857".into())
    } else {
        Ok(geometry)
    }
}
