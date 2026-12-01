#!/usr/bin/env nu

# Download the Norwegian Polar Institute's Svalbard terrain model (S0
# Terrengmodell, regional "Delmodell" blocks) and unpack it per UTM zone.
# Port of download-is.nu. Svalbard only; Jan Mayen is a separate NPI dataset.
#
# 36 zips, 9.35 GB, from a browsable listing with no API:
#
#     https://public.data.npolar.no/kartdata/S0_Terrengmodell/Delmodell/
#
# CC BY 4.0, and NPI add two conditions in _Lisens_License.txt: the data MUST
# be credited where used, and that licence file "must follow unmodified with
# all copies of the map data, parts of the map data, or derived data". One copy
# is therefore kept at $ROOT and must travel with anything built from this.
#
# RESOLUTION VARIES BY BLOCK: DTM5 almost everywhere, DTM2 over Bjornoya
# (block 13819) and DTM2_5 over Longyearbyen and Sveagruva. The finer blocks
# OVERLAP the 5 m ones they sit inside, so a mosaic must put them first or the
# 5 m will paint over them.
#
# TWO UTM ZONES, AND THE SEAM IS MOSTLY WATER. Blocks ending _33 are
# EPSG:25833, _35 are EPSG:25835, both properly declared in the GeoTIFFs --
# nothing has to be asserted here, unlike Latvia. Zone 33 is Spitsbergen and
# Bjornoya; zone 35 is Nordaustlandet, Kong Karls Land, Kvitoya and Hopen,
# which Hinlopen Strait separates from the rest. They are unpacked into
# separate directories because a VRT cannot mix CRS, so each zone is shaded on
# its own and registered separately, as the Spanish zones are.
#
# ZIPS CARRY CRC, so `unzip -t` is a real integrity check -- unlike the
# Latvian LAS, where laszip had to stand in for one.
#
# THE ICE CAPS ARE THE WEAK PART, NOT THE STRONG ONE. This is summer stereo
# photogrammetry; NPI put its uncertainty at 2-5 m "except in glaciated areas,
# where it can be somewhat higher", and featureless snow is exactly where
# stereo matching fails. The imagery is 2008-2012 (one 1990 block, one 2021),
# so Austfonna predates the Basin-3 surge that advanced its front from 2012.
# Measure voids over the ice before trusting the ice.
#
# Run via:
#   nu ~/fm/freemap-outdoor-map/scripts/download-sj.nu

# ── Configuration ─────────────────────────────────────────────────────────────

const ROOT    = "/run/media/martin/18TB/sj"
const ZIP_DIR = "/run/media/martin/18TB/sj/zip"
const BASE    = "https://public.data.npolar.no/kartdata/S0_Terrengmodell/Delmodell/"
const RETRIES = 3

# ── Helpers ───────────────────────────────────────────────────────────────────

# Zone directory from the trailing _33 / _35 of the block name.
def zone-dir [stem: string]: nothing -> string {
    if ($stem | str ends-with "_35") { $"($ROOT)/dtm35" } else { $"($ROOT)/dtm33" }
}

def get-zip [name: string]: nothing -> string {
    let zip = $"($ZIP_DIR)/($name)"
    let stem = ($name | str replace ".zip" "")
    let dir = (zone-dir $stem)
    let tif = $"($dir)/($stem).tif"

    if ($tif | path exists) and ((ls -l $tif | get 0.size | into int) > 0) { return "skip" }

    for attempt in 1..$RETRIES {
        if not ($zip | path exists) {
            let got = (
                do { (curl -sS -L --fail --retry 4 --retry-delay 5 --retry-all-errors
                        --max-time 3600 -A "curl" -o $zip $"($BASE)($name)") } | complete
            )
            if $got.exit_code != 0 { rm -f $zip; continue }
        }

        # The zip's own CRC is the integrity check.
        let ok = (do { ^unzip -t $zip } | complete)
        if $ok.exit_code != 0 { rm -f $zip; continue }

        mkdir $dir
        # Each archive holds <stem>/<something>.tif plus the licence text.
        let tmp = $"($ROOT)/.unpack"
        rm -rf $tmp
        mkdir $tmp
        do { ^unzip -q -o -j $zip -d $tmp } | complete | ignore

        let tifs = (glob $"($tmp)/*.tif")
        if ($tifs | is-empty) { rm -rf $tmp; rm -f $zip; continue }
        mv ($tifs | first) $tif

        # One copy of the licence, which must travel with derived data.
        let lic = (glob $"($tmp)/*Lisens*.txt")
        if ($lic | is-not-empty) and not ($"($ROOT)/_Lisens_License.txt" | path exists) {
            cp ($lic | first) $"($ROOT)/_Lisens_License.txt"
        }
        rm -rf $tmp
        rm -f $zip          # the tif is what we keep
        return "ok"
    }
    "fail"
}

# ── Listing ───────────────────────────────────────────────────────────────────

mkdir $ROOT
mkdir $ZIP_DIR

print $"==> listing ($BASE)"
let html = (curl -sS -L --fail --max-time 120 -A "curl" $BASE)
let names = (
    $html
      | parse -r '<A HREF="[^"]*/([^"/]+\.zip)"'
      | get capture0
      | uniq
      | sort
)
print $"==> ($names | length) zips in the listing"
if ($names | length) < 30 {
    print "==> REFUSING: the listing parsed to too few files; it has probably changed."
    exit 1
}

# ── Fetch ─────────────────────────────────────────────────────────────────────

mut failed = []
mut n = 0
let total = ($names | length)

for name in $names {
    $n = $n + 1
    let r = (get-zip $name)
    if $r == "fail" { $failed = ($failed | append $name) }
    print $"    ($n)/($total)  ($r)  ($name)"
}

print ""
for d in [$"($ROOT)/dtm33" $"($ROOT)/dtm35"] {
    if ($d | path exists) { print $"==> ($d): (glob $"($d)/*.tif" | length) tiles" }
}
if ($failed | is-not-empty) {
    print $"==> ($failed | length) failed; re-run to retry:"
    $failed | each {|s| print $"    ($s)" }
}
