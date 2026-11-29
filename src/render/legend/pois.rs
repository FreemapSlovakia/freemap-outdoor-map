use crate::render::{
    layers::{
        Category, Def, INACCESSIBLE_ZOOM_DELAY, Look, POI_ORDER, POIS, SHOP_TYPES,
        SUMMIT_CROSS_MIN_ZOOM, SpringLook, WAYMARKING_LEGEND_TYPES, drinkable_marks,
    },
    legend::{
        BuildOpts, LegendItem, LegendItemBuilder, Lend, MAX_LEGEND_ZOOM, Row, build_tags_map,
        leak_str,
        mapping::{self, MappingEntry},
    },
};
use geo::Point;
use indexmap::IndexMap;
use std::collections::{HashMap, HashSet};
use std::ops::RangeInclusive;
use std::sync::Arc;

/// Sample zoom when the legend is requested without one.
const PREFERRED_POI_ZOOM: u8 = 19;

pub fn pois(
    mapping_root: &mapping::MappingRoot,
    mapping_entries: &[MappingEntry],
    opts: BuildOpts,
) -> Vec<LegendItem<'static>> {
    let mut poi_tags: HashMap<&'static str, Vec<(&'static str, &'static str)>> = HashMap::new();
    let mut feature_alias_values: HashMap<&'static str, HashSet<&'static str>> = HashMap::new();
    let mut feature_alias_catchall: HashSet<&'static str> = HashSet::new();

    if let Some(pois) = mapping_root.tables.get("pois")
        && let Some(columns) = &pois.columns
    {
        for column in columns {
            if column.column_type != "mapping_value" {
                continue;
            }

            let Some(aliases) = &column.aliases else {
                continue;
            };

            for (key, values) in aliases {
                let key = leak_str(key);

                for (value, alias) in values {
                    let value = leak_str(value);
                    let alias = leak_str(alias);

                    if value == "__any__" {
                        feature_alias_catchall.insert(key);
                        poi_tags.entry(alias).or_default().push((key, "yes")); // "*"
                        continue;
                    }

                    feature_alias_values.entry(key).or_default().insert(value);

                    // Several values can alias to the same icon (e.g. both
                    // `obstacle=vegetation` and `obstacle=dense_vegetation` →
                    // `obstacle_vegetation`). They share the same tag key, so keep only
                    // the first one listed (the `aliases` IndexMap preserves YAML order)
                    // rather than letting a later value silently overwrite it.
                    let entry = poi_tags.entry(alias).or_default();

                    if !entry.iter().any(|(k, _)| *k == key) {
                        entry.push((key, value));
                    }
                }
            }
        }
    }

    for entry in mapping_entries {
        if entry.table != "pois" && entry.table != "sports"
            || feature_alias_catchall.contains(entry.key.as_str())
            || feature_alias_values
                .get(entry.key.as_str())
                .is_some_and(|values| values.contains(entry.value.as_str()))
        {
            continue;
        }

        let value = leak_str(&entry.value);
        let key = leak_str(&entry.key);

        poi_tags.entry(value).or_default().push((key, value));
    }

    poi_tags.entry("sport").or_default().push(("sport", "*"));
    poi_tags.entry("shop").or_default().push(("shop", "*"));

    struct PoiGroup {
        category: Category,
        tags: Vec<IndexMap<&'static str, &'static str>>,
        repr_typ: &'static str,
        zooms: RangeInclusive<u8>,
    }

    let mut poi_groups: IndexMap<&'static str, PoiGroup> = IndexMap::new();

    for typ in POI_ORDER.iter() {
        // `*_noname` types are the same feature as their named counterpart, drawn with
        // the same icon - listing them again would only repeat the entry with no tags
        // of their own to show.
        if typ.ends_with("_noname") || typ.starts_with("peak") && typ.len() == 5 {
            continue;
        }

        let Some(defs) = POIS.get(*typ) else {
            continue;
        };

        // Deepest zoom, so item ids stay the same at every zoom and a type drawn only at
        // MAX_LEGEND_ZOOM (the lowest-priority shops) still matches a definition.
        let Some(def) = defs.iter().find(|def| def.is_active_at(MAX_LEGEND_ZOOM)) else {
            continue;
        };

        let visual_key = def.legend_key(typ);

        let zooms = poi_zooms(defs);

        let entry = poi_groups.entry(visual_key).or_insert_with(|| PoiGroup {
            category: def.category,
            tags: Vec::new(),
            repr_typ: typ,
            zooms: zooms.clone(),
        });

        entry.tags.extend(build_poi_tags(typ, &poi_tags));

        // The group's zoom range is the union over its members, so the member standing for
        // it has to be one the renderer actually draws at the start of that range - not
        // whichever happens to rank highest. `swimming` shares the `water_park` icon but
        // only from z16, while the group starts at z14.
        if *zooms.start() < *entry.zooms.start() {
            entry.repr_typ = typ;
        }

        entry.zooms =
            (*entry.zooms.start()).min(*zooms.start())..=(*entry.zooms.end()).max(*zooms.end());
    }

    // Read the legend in the order the map reveals things: earliest zoom first, and within
    // a zoom the collision priority, which is a fair importance ranking. Priority alone
    // would look arbitrary here - a legend item shows its zoom range, so zoom is the one
    // ordering a reader can see the reason for.
    poi_groups.sort_by_cached_key(|_, group| {
        let rank = POI_ORDER
            .iter()
            .position(|typ| *typ == group.repr_typ)
            .unwrap_or(usize::MAX);

        (*group.zooms.start(), rank)
    });

    let members = members_by_visual_key();

    poi_groups
        .into_iter()
        .map(|(visual_key, group)| {
            let PoiGroup {
                category,
                tags,
                repr_typ,
                zooms,
            } = group;

            // Must land inside the item's own range or the swatch renders empty, as the
            // deepest tier of shops would. Clamping leaves every other item where it was.
            let preferred_zoom = PREFERRED_POI_ZOOM.clamp(*zooms.start(), *zooms.end());

            LegendItem::builder(
                format!("poi_{visual_key}").leak(),
                category,
                preferred_zoom,
                opts,
            )
            .zoom_range(*zooms.start(), *zooms.end())
            .add_tag_set(|mut ts| {
                for tag_set in &tags {
                    ts = ts.add_tags(|mut tb| {
                        for (k, v) in tag_set {
                            tb = tb.add(k, v);
                        }
                        tb
                    });
                }

                ts
            })
            .add_poi(repr_typ, HashMap::new(), category)
            .present_poi(members.get(visual_key), move |typ, look| {
                // A mineral spring has a glyph and an item of its own.
                !look.is_ruins
                    && look.def.legend_key(typ) == visual_key
                    && look.spring.as_ref().is_none_or(|spring| !spring.mineral)
            })
            .build()
        })
        .chain(
            [
                (("hot", "true"), ("natural", "hot_spring")),
                (
                    ("water_characteristic", "mineral"),
                    ("water_characteristic", "mineral"),
                ),
                (("refitted", "yes"), ("refitted", "yes")),
                (("intermittent", "yes"), ("intermittent", "yes")),
            ]
            .map(|((prop_name, prop_value), (tag_key, tag_value))| {
                LegendItem::builder(
                    format!("poi_spring_{tag_key}_{tag_value}").leak(),
                    Category::Water,
                    PREFERRED_POI_ZOOM,
                    opts,
                )
                .add_tag_set(|mut ts| {
                    ts = ts.add_tags(|tags| {
                        tags.add(
                            "natural",
                            if tag_value == "hot_spring" {
                                "hot_spring"
                            } else {
                                "spring"
                            },
                        )
                        .add(tag_key, tag_value)
                    });

                    if prop_name == "intermittent" {
                        ts = ts
                            .add_tags(|tags| tags.add("natural", "spring").add("seasonal", "yes"));
                    }

                    ts
                })
                .zoom_range_of(poi_zooms_of("spring"))
                .add_poi(
                    "spring",
                    HashMap::<String, Option<String>>::from([(
                        prop_name.to_string(),
                        Some(prop_value.to_string()),
                    )]),
                    Category::Water,
                )
                .present_poi(members.get("spring"), move |_, look| {
                    look.spring
                        .as_ref()
                        .is_some_and(|spring| spring_shows(spring, prop_name, prop_value))
                })
                .build()
            }),
        )
        .chain(
            // One item per glyph and marker value, drawn as that glyph with it, listing
            // the types `drinkable_marks` puts that marker on. Water points and
            // `amenity=drinking_water` share a glyph. The spring ids are linked from
            // taginfo.json.
            [
                ("spring", &[("natural", "spring")][..]),
                ("water_well", &[("man_made", "water_well")]),
                (
                    "drinking_water",
                    &[("amenity", "water_point"), ("amenity", "drinking_water")],
                ),
                ("fountain", &[("amenity", "fountain")]),
                ("watering_place", &[("amenity", "watering_place")]),
            ]
            .into_iter()
            .flat_map(|(visual_key, types)| {
                let members = &members;

                [true, false].into_iter().filter_map(move |drinkable| {
                    let marked: Vec<_> = types
                        .iter()
                        .filter(|(_, typ)| {
                            let (marks_yes, marks_no) = drinkable_marks(typ);

                            if drinkable { marks_yes } else { marks_no }
                        })
                        .collect();

                    let &&(_, repr_typ) = marked.first()?;

                    let value = if drinkable { "yes" } else { "no" };

                    Some(
                        LegendItem::builder(
                            format!("poi_{repr_typ}_drinking_water_{value}").leak(),
                            Category::Water,
                            PREFERRED_POI_ZOOM,
                            opts,
                        )
                        .add_tag_set(|mut ts| {
                            for &&(key, typ) in &marked {
                                ts = ts.add_tags(|tags| {
                                    tags.add(key, typ).add("drinking_water", value)
                                });
                            }

                            ts
                        })
                        // `no` holds every one of these back, as it does on the map.
                        .zoom_range_of(if drinkable {
                            poi_zooms_of(repr_typ)
                        } else {
                            poi_zooms_inaccessible(repr_typ)
                        })
                        .add_poi(
                            repr_typ,
                            HashMap::<String, Option<String>>::from([(
                                "drinkable".into(),
                                Some(value.into()),
                            )]),
                            Category::Water,
                        )
                        .present_poi(members.get(visual_key), move |typ, look| {
                            look.def.legend_key(typ) == visual_key
                                && look.drinkable == Some(drinkable)
                        })
                        .build(),
                    )
                })
            }),
        )
        .chain([{
            let zooms = poi_zooms_of("peak");

            LegendItem::builder(
                "poi_peak_summit_cross",
                Category::NaturalPoi,
                PREFERRED_POI_ZOOM,
                opts,
            )
            .add_tag_set(|ts| {
                ts.add_tags(|tags| tags.add("natural", "peak").add("summit:cross", "yes"))
            })
            .zoom_range_of(zooms)
            // Below it the same peak is drawn, only without the cross.
            .min_zoom_unprobeable(SUMMIT_CROSS_MIN_ZOOM)
            .add_poi(
                "peak",
                HashMap::<String, Option<String>>::from([(
                    "summit_cross".into(),
                    Some("yes".into()),
                )]),
                Category::NaturalPoi,
            )
            .present_poi(members.get("peak"), |_, look| look.summit_cross)
            .build()
        }])
        .chain([{
            LegendItem::builder("private_poi", Category::Other, 19, opts)
                .add_tag_set(|ts| {
                    ts.add_tags(|tags| tags.add("access", "private"))
                        .add_tags(|tags| tags.add("access", "no"))
                })
                .zoom_range_of(poi_zooms_inaccessible("picnic_shelter"))
                .add_poi(
                    "picnic_shelter",
                    HashMap::<String, Option<String>>::from([(
                        "access".into(),
                        Some("private".into()),
                    )]),
                    Category::Other,
                )
                .present_poi(None, |_, look| look.restricted_glow())
                .build()
        }])
        .chain([{
            // `ruins=*` takes over the icon of whatever POI carries it, keeping that
            // POI's own zooms and label. Drawn on a chalet because a bare `ruins=yes`
            // has no primary tag, so it is never imported and renders nothing on its
            // own - `historic=ruins`, the plain ruins entry, covers that spelling. The
            // chalet is only the carrier, so it stays out of the tags: the entry is
            // about the modifier, whatever it is attached to, the same way `private_poi`
            // above lists `access` alone.
            LegendItem::builder("ruins_poi", Category::Other, 19, opts)
                .add_tag_set(|ts| ts.add_tags(|tags| tags.add("ruins", "yes")))
                .zoom_range_of(poi_zooms_of("chalet"))
                .add_poi(
                    "chalet",
                    HashMap::<String, Option<String>>::from([("ruins".into(), Some("yes".into()))]),
                    Category::Other,
                )
                .present_poi(None, |_, look| look.is_ruins)
                .build()
        }])
        .collect()
}

/// Every POI type by the legend item its icon is listed under, the `_noname`
/// variants included.
fn members_by_visual_key() -> HashMap<&'static str, Vec<&'static str>> {
    let mut members: HashMap<&'static str, Vec<&'static str>> = HashMap::new();

    for (typ, defs) in POIS.iter() {
        for def in defs {
            let key = def.legend_key(typ);

            let types = members.entry(key).or_default();

            if !types.contains(typ) {
                types.push(typ);
            }
        }
    }

    members
}

/// Whether a spring drawn with `look` shows what the `poi_spring_*` item for
/// `prop = value` is about.
fn spring_shows(look: &SpringLook, prop: &str, value: &str) -> bool {
    match (prop, value) {
        ("water_characteristic", _) => look.mineral,
        ("refitted", _) => look.refitted,
        ("hot", _) => look.hot,
        ("intermittent", _) => look.intermittent,
        _ => false,
    }
}

/// Zooms at which the POI layer draws any of these definitions, straight from the renderer's
/// own table, narrowed by the zoom the `poi_icons` stage is gated at in `layers::pipeline`.
fn poi_zooms(defs: &[Def]) -> RangeInclusive<u8> {
    const POI_ICONS_FROM_ZOOM: u8 = 10;

    let (min_zoom, max_zoom) = defs
        .iter()
        .map(Def::zoom_span)
        .fold((u8::MAX, 0), |(min_zoom, max_zoom), (from, to)| {
            (min_zoom.min(from), max_zoom.max(to))
        });

    min_zoom.max(POI_ICONS_FROM_ZOOM)..=max_zoom.min(MAX_LEGEND_ZOOM)
}

/// [`poi_zooms_of`], held back the way a POI you cannot reach or use is.
fn poi_zooms_inaccessible(typ: &str) -> RangeInclusive<u8> {
    let zooms = poi_zooms_of(typ);

    (*zooms.start() + INACCESSIBLE_ZOOM_DELAY)..=*zooms.end()
}

/// [`poi_zooms`] for a single POI type.
fn poi_zooms_of(typ: &str) -> RangeInclusive<u8> {
    POIS.get(typ)
        .map_or(0..=MAX_LEGEND_ZOOM, |defs| poi_zooms(defs))
}

/// One tag set per way of tagging the type; most have one.
fn build_poi_tags(
    typ: &'static str,
    poi_tags: &HashMap<&'static str, Vec<(&'static str, &'static str)>>,
) -> Vec<IndexMap<&'static str, &'static str>> {
    let mut tags = vec![];
    // Other tags drawn as the same type, each a complete tag set of its own.
    let mut alternatives: Vec<&[(&'static str, &'static str)]> = vec![];

    // `mapping.yaml` maps `shop: __any__`, so these types carry no tag of their own for
    // `mapping_entries` to find and the legend would show a nameless row.
    if SHOP_TYPES.contains(&typ) {
        tags.push(("shop", typ));
    } else if matches!(
        typ,
        "shopping_cart"
            | "lean_to"
            | "public_transport"
            | "picnic_shelter"
            | "basic_hut"
            | "weather_shelter"
    ) {
        tags.push(("amenity", "shelter"));
        tags.push(("shelter_type", typ));
    } else {
        let mut override_key = None;

        match typ {
            s if typ.starts_with("tower_") || typ.starts_with("mast_") => {
                let (man_made, rest) = s.split_once('_').expect("matched a name containing '_'");

                tags.push(("man_made", man_made));

                // The query builds `[construction_][type]`.
                let (construction, kind) = match rest {
                    "lattice" | "dish" | "dome" => (Some(rest), None),
                    _ => rest
                        .strip_prefix("lattice_")
                        .map_or((None, Some(rest)), |kind| (Some("lattice"), Some(kind))),
                };

                if let Some(construction) = construction {
                    tags.push(("tower:construction", construction));
                }

                if let Some(kind) = kind {
                    tags.push(("tower:type", kind));
                }
            }
            "telescope_dish" => {
                override_key = Some("telescope");
                tags.push(("telescope:type", "radio"));
            }
            "telescope_dome" => {
                override_key = Some("telescope");
                tags.push(("telescope:type", "optical"));
            }
            "excrement_bags" | "parking_tickets" | "public_transport_tickets" => {
                tags.push(("amenity", "vending_machine"));
                tags.push(("vending", typ));
            }
            // Implied, but the tag an EV driver looks for.
            "charging_station" => {
                tags.push(("motorcar", "yes"));
            }
            "charging_station_bicycle" => {
                override_key = Some("charging_station");
                tags.push(("bicycle", "yes"));
            }
            "charging_station_scooter" => {
                override_key = Some("charging_station");
                tags.push(("scooter", "yes"));
                alternatives.push(&[("motorcycle", "yes"), ("amenity", "charging_station")]);
            }
            "charging_station_other" => {
                override_key = Some("charging_station");
                tags.push(("motorcar", "no"));
            }
            // The query draws both as springs.
            "spring" => {
                alternatives.push(&[("natural", "geyser")]);
                alternatives.push(&[("man_made", "spring_box")]);
            }
            "memorial_plaque" | "memorial_statue" | "memorial_bust" | "memorial_stone" => {
                override_key = Some("memorial");
                tags.push(("memorial", &typ[9..]));
            }
            "tree_protected" => {
                override_key = Some("tree");
                tags.push(("protected", "yes"));
            }
            "tree" => {
                tags.push(("denotation", "natural_monument"));
            }
            "generator_wind" => {
                tags.push(("power", "generator"));
                tags.push(("generator:source", "wind")); // OR method = 'wind_turbine'
            }
            // These reach the map only through the `building` of `osm_place_of_worships` or
            // the `type` of `osm_buildings`, neither a `mapping_value` - so unlike most types they
            // have no entry in mapping.yaml to fall through to, and a missing arm here
            // leaves the item with no tags at all.
            "church" | "chapel" | "synagogue" | "mosque" | "cathedral" | "temple" => {
                tags.push(("building", typ));
            }
            "disused_mine" | "disused_adit" | "disused_mineshaft" => {
                override_key = Some(&typ[8..]);
                tags.push(("disused", "yes"));
            }
            // As above. Their `abandoned:man_made=*` alias does have a mapping entry, but no
            // reader can be expected to recognise the lifecycle prefix, so say it the same
            // way the disused pair does.
            "abandoned_adit" | "abandoned_mineshaft" => {
                override_key = Some(&typ[10..]);
                tags.push(("abandoned", "yes"));
            }
            // The generic obstacle icon is the `obstacle=*` catch-all (every
            // `obstacle_%` value except tree/vegetation collapses to `obstacle` in the
            // query), so represent it with the wildcard rather than a single value.
            "obstacle" => {
                tags.push(("obstacle", "*"));
            }
            _ => {}
        }

        if let Some(pairs) = poi_tags.get(override_key.unwrap_or(typ)) {
            for (key, value) in pairs {
                if *key == "information" {
                    tags.push(("tourism", key));
                }

                tags.push((key, value));
            }
        }
    }

    let mut sets = vec![build_tags_map(tags)];

    sets.extend(
        alternatives
            .into_iter()
            .map(|alt| build_tags_map(alt.to_vec())),
    );

    sets
}

impl LegendItemBuilder<'_> {
    /// The item is drawn wherever the POI layers fetch a row of one of `types` (of any
    /// type, when `None`) that passes `when`.
    fn present_poi(
        self,
        types: Option<&Vec<&'static str>>,
        when: impl Fn(&str, &Look) -> bool + Send + Sync + 'static,
    ) -> Self {
        let types = types.map_or(&[] as &[&str], Vec::as_slice);

        // Only rows the POI layer draws at the render's zoom.
        let test = Arc::new(move |row: &Row| {
            let (Ok(typ), Some(look)) = (row.get_string("type"), row.poi_look()) else {
                return false;
            };

            when(typ, look)
        });

        // Waymarking is drawn by a stage of its own on an overlay.
        ["poi_icons", "waymarking"]
            .into_iter()
            .fold(self, |builder, stage| {
                let test = Arc::clone(&test);

                builder.rule(
                    stage,
                    types,
                    Some(Box::new(move |row| test(row))),
                    true,
                    Some(POI_NAME),
                )
            })
    }

    fn add_poi(
        self,
        typ: &'static str,
        extra: HashMap<String, Option<String>>,
        category: Category,
    ) -> Self {
        // Explicit per-category lookup table; clearer than merged arms.
        #[allow(clippy::match_same_arms)]
        let bg = match category {
            Category::RoadsAndPaths => "meadow",
            Category::Railway => "residential",
            Category::Transport => "residential",
            Category::Water => "meadow",
            Category::Terrain => "wood",
            Category::NaturalPoi => "wood",
            Category::Landcover => "",
            Category::Borders => "",
            Category::Accommodation => "residential",
            Category::GastroPoi => "commercial",
            Category::Shop => "commercial",
            Category::Sport => "pitch",
            Category::Tourism => "meadow",
            Category::Culture => "residential",
            Category::Historic => "residential",
            Category::Religion => "residential",
            Category::Institution => "residential",
            Category::Finance => "residential",
            Category::Health => "residential",
            Category::ManMade => "residential",
            Category::Barrier => "meadow",
            Category::Facility => "residential",
            Category::Other => "residential",
        };

        // Lowered for its label when it is drawn, see `place_pois`.
        let point = Point::new(0.0, 0.0);

        let waymarking = WAYMARKING_LEGEND_TYPES.contains(&typ);

        // Only the waymarking samples need the map twice; everything else moves
        // it into the one call.
        let second = waymarking.then(|| extra.clone());

        let item = self.add_landcover(bg).add_feature("pois", |b| {
            b.with("type", typ)
                .with_name()
                .with("extra", extra)
                .with("geometry", point)
        });

        // Waymarking is drawn by the POI layer on the map and by a layer of its
        // own on an overlay, so its samples are filed under both — or an overlay
        // carrying guideposts would have no legend item for them.
        match second {
            Some(extra) => item.add_feature("waymarking", |b| {
                b.with("type", typ)
                    .with_name()
                    .with("extra", extra)
                    .with("geometry", point)
            }),
            None => item,
        }
    }
}

/// A POI's name, in the font its definition labels it in.
const POI_NAME: Lend = Lend::name(|row| {
    row.poi_look()
        .filter(|look| look.labelled(row.zoom()))
        .map(|look| look.def.label_flo())
});
