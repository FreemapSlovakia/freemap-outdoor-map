#!/usr/bin/env nu

# Write <base>/<key>/attribution.json for every hillshading dataset present, so
# GET /licenses can resolve the `shading:<key>` and `contours:<key>` codes tiles
# carry. Skips keys with no final.tif, and is safe to re-run.
#
#   nu scripts/write-dtm-attribution.nu /home/martin/14TB/hillshading
#
# `covers` lists both namespaces because every contour set here is contoured from
# the same national DEM the shading comes from — contours-de-sn.nu contours what
# shading-de-sn.nu emitted, and so on. A region that ever takes its contours from
# a different provider drops "contours" here and gets its own entry instead.
#
# ITALY IS EIGHTEEN SOURCES FROM EIGHTEEN AUTHORITIES, each its own dataset so a
# tile credits only what it drew from. Thirteen are CC BY 4.0, four IODL 2.0, and
# Bolzano is CC0. Three were ambiguous in the survey and are recorded here as the
# reading they were given, so a later check knows what to re-check:
#
#   it_sardegna  the 1 m lidar is listed as CC BY 4.0 in one place and CC BY-SA
#                3.0 in another. Taken as CC BY 4.0. Share-alike would reach the
#                derived hillshade, so this is the one worth confirming.
#   it_toscana   region tiles are CC BY 4.0, ministry tiles CC BY-SA 3.0 IT; the
#                ministry ones came from PST instead, so this is taken as CC BY 4.0.
#   it_fvg05     the dataset's own licence field is empty and the region-wide rule
#                is IODL 2.0, which is what is used; the catalogue says CC BY 4.0.
#
# The 2019-21 Toscana lidar (CC BY-NC-SA) and the alspergis mirror of Lombardia's
# DTM are NOT the sources here; both are non-commercial and unusable.

# The elevation API keeps its own table, in
# /fm/storage1/backend.freemap.sk-data/elevation-sources/*/source.json on fm6 (a git
# repo). Add a dataset there too, but do not copy its wording back here: these credits
# are for a derived raster, so dl-de and CC BY want the modification marked — the rows
# below carry "(Daten geändert)" and "— modified" where the API's do not.

# Shading detailed enough to show cliffs and embankments on its own, written as
# `"feature_lines": true`: the renderer masks those lines wherever it covers the tile.
def feature_line_keys [] {
  [
    at be_vlg be_wal cz de_bb de_bw de_by de_hb de_he de_hh de_mv de_ni de_nw de_rp
    de_sh de_sl de_sn de_st de_th dk ee en es hr lu lv nl no pl se si sk wls
  ]
}

def sources [] {
  [
    {
      key: "_"
      sources: [
        {
          title: "GEDTM30"
          url: "https://codeberg.org/openlandmap/GEDTM30"
        }
      ]
    }
    {
      key: "at"
      sources: [
        {
          title: "ALS DTM: Digitales Geländemodell Österreich (Geoland.at open data)"
          url: "https://www.data.gv.at/katalog/dataset/d88a1246-9684-480b-a480-ff63286b35b7"
        }
      ]
    }
    {
      key: "be_vlg"
      sources: [
        {
          title: "DHMV II 1 m — Bron: Digitaal Vlaanderen (Modellicentie gratis hergebruik)"
          url: "https://metadata.vlaanderen.be/srv/dut/catalog.search#/metadata/f52b1a13-86bc-4b64-8256-88cc0d1a8735"
        }
      ]
    }
    {
      key: "be_wal"
      sources: [
        {
          title: "MNT 1 m 2021–2022: © Service public de Wallonie (SPW), CC BY 4.0 — modified"
          url: "https://geoportail.wallonie.be/catalogue/fe13bc84-e371-46ca-9632-8ad4139f1ee5.html"
        }
      ]
    }
    {
      key: "ch"
      sources: [
        {
          title: "swissALTI3D: © swisstopo"
          url: "https://www.swisstopo.admin.ch/en/height-models/swissalti3d.html"
        }
      ]
    }
    {
      key: "cz"
      sources: [
        {
          title: "DMR 5G: ČÚZK Geoportál"
          url: "https://geoportal.cuzk.cz/(S(a21rqp1jhcnkz4iqcen2w50l))/Default.aspx?head_tab=sekce-02-gp&lng=EN&menu=302&metadataID=CZ-CUZK-DMR5G-V&mode=TextMeta&side=vyskopis"
        }
      ]
    }
    {
      key: "de_bb"
      sources: [
        {
          title: "© GeoBasis-DE/LGB, dl-de/by-2-0 (Daten geändert)"
          url: "https://geobasis-bb.de/lgb/de/startseite/geodaten/3d-produkte/gelaendemodell/"
        }
      ]
    }
    {
      key: "de_bw"
      sources: [
        {
          title: "Datenquelle: LGL, www.lgl-bw.de, dl-de/by-2-0"
          url: "https://opengeodata.lgl-bw.de/"
        }
      ]
    }
    {
      key: "de_by"
      sources: [
        {
          title: "Bayerische Vermessungsverwaltung: DGM1 1 m, dl-de/by-2-0"
          url: "https://geodaten.bayern.de/opengeodata/OpenDataDetail.html?pn=dgm1"
        }
      ]
    }
    {
      key: "de_hb"
      sources: [
        {
          title: "Landesamt GeoInformation Bremen, CC BY 4.0 (Daten geändert)"
          url: "https://www.geo.bremen.de/"
        }
      ]
    }
    {
      key: "de_he"
      sources: [
        {
          title: "Geobasisdaten © Hessische Verwaltung für Bodenmanagement und Geoinformation (HVBG): DGM1 1 m, dl-de/zero-2-0"
          url: "https://gds.hessen.de"
        }
      ]
    }
    {
      key: "de_hh"
      sources: [
        {
          title: "Freie und Hansestadt Hamburg, Landesbetrieb Geoinformation und Vermessung (LGV), dl-de/by-2-0 (Daten geändert)"
          url: "https://www.hamburg.de/politik-und-verwaltung/behoerden/behoerde-fuer-stadtentwicklung-und-wohnen/aemter-und-landesbetrieb/landesbetrieb-geoinformation-und-vermessung"
        }
      ]
    }
    {
      key: "de_mv"
      sources: [
        {
          title: "© GeoBasis-DE/M-V 2026, CC BY 4.0 (Daten geändert)"
          url: "https://www.geodaten-mv.de/"
        }
      ]
    }
    {
      key: "de_ni"
      sources: [
        {
          title: "Landesamt für Geoinformation und Landesvermessung Niedersachsen (LGLN): DGM1 1 m, CC BY 4.0"
          url: "https://ni-lgln-opengeodata.hub.arcgis.com/items/18cc3ed281db489e9b4d47c835f14ea9"
        }
      ]
    }
    {
      key: "de_nw"
      sources: [
        {
          title: "Land Nordrhein-Westfalen / Geobasis NRW (2022): DGM1 1 m, dl-de/zero-2-0"
          url: "https://open.nrw/dataset/0c6796e5-9eca-4ae6-8b32-1fcc5ae5c481"
        }
      ]
    }
    {
      key: "de_rp"
      sources: [
        {
          title: "©GeoBasis-DE / LVermGeoRP 2026, dl-de/by-2-0, www.lvermgeo.rlp.de (Daten geändert)"
          url: "https://lvermgeo.rlp.de"
        }
      ]
    }
    {
      key: "de_sh"
      sources: [
        {
          title: "© GeoBasis-DE/LVermGeo SH, CC BY 4.0 (Daten geändert)"
          url: "https://geodaten.schleswig-holstein.de/"
        }
      ]
    }
    {
      key: "de_sl"
      sources: [
        {
          title: "© GeoBasis DE/LVGL-SL, dl-de/by-2-0 (Daten geändert)"
          url: "https://www.saarland.de/lvgl/DE/home/home_node.html"
        }
      ]
    }
    {
      key: "de_sn"
      sources: [
        {
          title: "GeoSN (Staatsbetrieb Geobasisinformation und Vermessung Sachsen): DGM1 1 m, dl-de/by-2-0"
          url: "https://www.geodaten.sachsen.de/digitale-hoehenmodelle-3994.html"
        }
      ]
    }
    {
      key: "de_st"
      sources: [
        {
          title: "LVermGeo Sachsen-Anhalt: DGM1 1 m, dl-de/by-2-0"
          url: "https://www.lvermgeo.sachsen-anhalt.de/de/gdp-dgm1-landesweit.html"
        }
      ]
    }
    {
      key: "de_th"
      sources: [
        {
          title: "GDI-Th, Freistaat Thüringen: DGM1 1 m, dl-de/by-2-0"
          url: "https://www.geoportal-th.de/de-de/Downloadbereiche/Download-Offene-Geodaten-Th%C3%BCringen/Download-H%C3%B6hendaten"
        }
      ]
    }
    {
      key: "dk"
      sources: [
        {
          title: "Danmarks Højdemodel / Terræn: Klimadatastyrelsen"
          url: "https://dataforsyningen.dk/data/930"
        }
      ]
    }
    {
      key: "ee"
      sources: [
        {
          title: "Estonian DTM 1 m (extracted 2026-10-18): Maa- ja Ruumiamet"
          url: "https://geoportaal.maaamet.ee/est/ruumiandmed/korgusandmed-p508.html"
        }
      ]
    }
    {
      key: "en"
      sources: [
        {
          title: "LIDAR Composite DTM 1 m (England, OGL v3): © Environment Agency copyright and/or database right 2022. All rights reserved."
          url: "https://www.data.gov.uk/dataset/01b3ee39-da3f-47b6-83da-dc98e73a461f/lidar-composite-digital-terrain-model-dtm-1m"
        }
      ]
    }
    {
      key: "es"
      sources: [
        {
          title: "MDT05: IGN (CNIG)"
          url: "https://centrodedescargas.cnig.es/CentroDescargas/modelos-digitales-elevaciones"
        }
      ]
    }
    {
      key: "fi"
      sources: [
        {
          title: "Korkeusmalli 2 m: Maanmittauslaitos"
          url: "https://www.maanmittauslaitos.fi/en/maps-and-spatial-data/datasets-and-interfaces/product-descriptions/elevation-model-2-m"
        }
      ]
    }
    {
      key: "fr"
      sources: [
        {
          title: "RGE ALTI: IGN (Etalab Open Licence)"
          url: "https://geoservices.ign.fr/rgealti"
        }
      ]
    }
    {
      key: "hr"
      sources: [
        {
          title: "DMR: Državna geodetska uprava"
          url: "https://dgu.gov.hr/proizvodi-i-usluge/podaci-topografske-izmjere/digitalni-model-reljefa/180"
        }
      ]
    }
    {
      key: "hu"
      sources: [
        {
          title: "GEM-15: Google's Global Elevation Models at 15 m (CC BY 4.0) — modified"
          url: "https://developers.google.com/earth-engine/datasets/catalog/projects_climate-and-sustainability_assets_gem-15_v1"
        }
        {
          title: "Copernicus DEM GLO-30 (© DLR e.V. 2010-2014, © Airbus Defence and Space GmbH) — void fill only"
          url: "https://doi.org/10.5270/ESA-c5d3d65"
        }
      ]
    }
    {
      key: "it"
      sources: [
        {
          title: "HR-DTM 5 m: IRPI-CNR"
          url: "https://doi.org/10.5281/zenodo.18335145"
        }
      ]
    }
    {
      key: "it_basilicata5"
      sources: [
        {
          title: "DTM 5 m RSDI: Regione Basilicata, IODL 2.0 — dati modificati"
          url: "https://rsdi.regione.basilicata.it/"
        }
      ]
    }
    {
      key: "it_bolzano"
      sources: [
        {
          title: "DTM 2,5 m: Provincia Autonoma di Bolzano – Alto Adige, CC0"
          url: "https://data.civis.bz.it/"
        }
      ]
    }
    {
      key: "it_campania5"
      sources: [
        {
          title: "DTM 5 m da CTR2020/DBT: Regione Campania, CC BY 4.0 — dati modificati"
        }
      ]
    }
    {
      key: "it_emilia05"
      sources: [
        {
          title: "DTM 0,5 m 2023–24 e 2025–26: Regione Emilia-Romagna, CC BY 4.0 — dati modificati"
          url: "https://geoportale.regione.emilia-romagna.it/"
        }
      ]
    }
    {
      key: "it_emilia5"
      sources: [
        {
          title: "DTM 5 m: Regione Emilia-Romagna, CC BY 4.0 — dati modificati"
          url: "https://geoportale.regione.emilia-romagna.it/"
        }
      ]
    }
    {
      key: "it_fvg05"
      sources: [
        {
          title: "LiDAR RAFVG 2017–20, 0,5 m: Regione Autonoma Friuli Venezia Giulia, IODL 2.0 — dati modificati"
          url: "https://irdat.regione.fvg.it/"
        }
      ]
    }
    {
      key: "it_hrdtm"
      sources: [
        {
          title: "HR-DTM 5 m v1.2: CNR-IRPI, CC BY 4.0 — dati modificati"
          url: "https://doi.org/10.5281/zenodo.18335145"
        }
      ]
    }
    {
      key: "it_lazio5"
      sources: [
        {
          title: "DTM 5 m 2002–03: Regione Lazio, CC BY 4.0 — dati modificati"
          url: "https://geoportale.regione.lazio.it/"
        }
      ]
    }
    {
      key: "it_lombardia5"
      sources: [
        {
          title: "DTM 5×5 ed. 2015: Regione Lombardia, CC BY 4.0 — dati modificati"
          url: "https://www.cartografia.servizirl.it/"
        }
      ]
    }
    {
      key: "it_piemonte5"
      sources: [
        {
          title: "DTM 5 m, Ripresa ICE 2009–11: Regione Piemonte – SITA, CC BY 4.0 — dati modificati"
          url: "https://www.geoportale.piemonte.it/"
        }
      ]
    }
    {
      key: "it_pst"
      sources: [
        {
          title: "Piano Straordinario di Telerilevamento, DTM LiDAR: Ministero dell'Ambiente e della Sicurezza Energetica, CC BY 4.0 — dati modificati"
          url: "https://sim.mase.gov.it/"
        }
      ]
    }
    {
      key: "it_puglia8"
      sources: [
        {
          title: "DTM 8 m da CTR 1:5000 (2006–07): Regione Puglia, IODL 2.0 — dati modificati"
          url: "https://cartografia.sit.puglia.it/"
        }
      ]
    }
    {
      key: "it_sardegna"
      sources: [
        {
          title: "DTM 1 m da LiDAR: Regione Autonoma della Sardegna, CC BY 4.0 — dati modificati"
          url: "https://www.sardegnageoportale.it/"
        }
      ]
    }
    {
      key: "it_sicilia"
      sources: [
        {
          title: "MDT 2 m, volo ATA 2012–13: Regione Siciliana, CC BY 4.0 — dati modificati"
          url: "https://www.sitr.regione.sicilia.it/"
        }
      ]
    }
    {
      key: "it_toscana"
      sources: [
        {
          title: "LiDAR lidar2k 2004–17: Regione Toscana, CC BY 4.0 — dati modificati"
          url: "https://dati.toscana.it/"
        }
      ]
    }
    {
      key: "it_trento"
      sources: [
        {
          title: "LiDAR PAT 2014 e 2018: Provincia Autonoma di Trento, CC BY 4.0 — dati modificati"
          url: "https://dati.trentino.it/"
        }
      ]
    }
    {
      key: "it_vda"
      sources: [
        {
          title: "DTM 2005/2008, 2 m: Regione Autonoma Valle d'Aosta, CC BY 4.0 — dati modificati"
          url: "https://geoportale.regione.vda.it/"
        }
      ]
    }
    {
      key: "it_veneto5"
      sources: [
        {
          title: "DTM da LiDAR 5 m (2024): Regione del Veneto, IODL 2.0 — dati modificati"
          url: "https://idt2.regione.veneto.it/"
        }
      ]
    }
    {
      key: "lu"
      sources: [
        {
          title: "MNT LiDAR 2024: Administration du cadastre et de la topographie (CC0)"
          url: "https://data.public.lu/en/datasets/lidar-2024-releve-3d-du-territoire-luxembourgeois/"
        }
      ]
    }
    {
      key: "lv"
      sources: [
        {
          title: "Latvian airborne laser scanning, cycle 1, class 2 ground (CC BY 4.0): Latvijas Ģeotelpiskās informācijas aģentūra — modified"
          url: "https://www.lgia.gov.lv/en/atvertie-dati"
        }
      ]
    }
    {
      key: "nl"
      sources: [
        {
          title: "Actueel Hoogtebestand Nederland (AHN5): DTM 1 m, CC0"
          url: "https://www.ahn.nl/"
        }
      ]
    }
    {
      key: "no"
      sources: [
        {
          title: "DTM: Kartverket (NLOD 2.0)"
          url: "https://hoydedata.no/"
        }
      ]
    }
    {
      key: "pl"
      sources: [
        {
          title: "NMT: GUGiK"
          url: "https://www.geoportal.gov.pl/"
        }
      ]
    }
    {
      key: "se"
      sources: [
        {
          title: "Markhöjdmodell Nedladdning: Lantmäteriet"
          url: "https://www.lantmateriet.se/en/geodata/our-products/product-list/elevation-model-download/"
        }
      ]
    }
    {
      key: "si"
      sources: [
        {
          title: "DMR: Ministrstvo za okolje in prostor"
          url: "https://gis.arso.gov.si/evode/profile.aspx?id=atlas_voda_Lidar@Arso"
        }
      ]
    }
    {
      key: "sk"
      sources: [
        {
          title: "DMR 5.0: ÚGKK SR"
          url: "https://www.skgeodesy.sk/gku/produkty-sluzby/na-stiahnutie/zbgis.html#lls"
        }
      ]
    }
    {
      key: "wls"
      sources: [
        {
          title: "LiDAR DTM 1 m (Wales, OGL v3): © Welsh Government and Natural Resources Wales. All rights reserved."
          url: "https://datamap.gov.wales/maps/lidar-data-download/"
        }
      ]
    }
  ]
}

def main [
  base: path  # hillshading base directory, the one MAPRENDER_HILLSHADING_BASE_PATH points at
] {
  if not ($base | path exists) {
    error make { msg: $"no such directory: ($base)" }
  }

  let known = (sources | get key)

  for entry in (sources) {
    let dir = ($base | path join $entry.key)

    if not (($dir | path join "final.tif") | path exists) {
      continue
    }

    let out = ($dir | path join "attribution.json")

    let attribution = {
      covers: ["shading", "contours"]
      sources: $entry.sources
    }

    if $entry.key in (feature_line_keys) {
      $attribution | insert feature_lines true
    } else {
      $attribution
    } | to json --indent 2 | save --force $out

    print $"wrote ($out)"
  }

  # A dataset with no row above would silently serve an unresolvable code.
  let missing = (
    ls $base
    | where type == dir
    | get name
    | path basename
    | where {|key| (($base | path join $key "final.tif") | path exists) and ($key not-in $known) }
  )

  if ($missing | is-not-empty) {
    print $"no attribution defined for: ($missing | str join ', ')"
  }
}
