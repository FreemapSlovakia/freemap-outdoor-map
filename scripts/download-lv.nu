#!/usr/bin/env nu

# Download Latvia's open airborne laser scanning (LGIA, cycle 1) and keep it as
# LAZ. Port of download-ro.nu / download-is.nu.
#
# 65917 tiles of 1 km, CC BY 4.0, no authentication, from a plain list of URLs:
#
#     https://s3.storage.pub.lvdc.gov.lv/lgia-opendata/las/LGIA_OpenData_las_saites.txt
#
# THE DELIVERY IS UNCOMPRESSED .las AND IT IS ENORMOUS: mean 227 MB over 90
# tiles sampled across the country, so ~15 TB raw. laszip gets 6.3x on it,
# still 2.4 TB, so EVERY TILE IS COMPRESSED ON ARRIVAL AND THE .las DELETED.
#
# LAS CARRIES NO CRC, so laszip reading every point IS the integrity check the
# format does not provide. It writes <stem>.laz.part and renames only on
# success: a killed run leaves a .part the next run overwrites, never a
# truncated .laz that the skip check would take for a finished tile.
#
# CRS IS NOT IN THE FILES -- every tile has VLRs: 0, no GeoKeyDirectoryTag --
# and LGIA's own pages disagree, the English one saying LKS-92 TM and the
# Latvian one LKS-2020 TM. It is EPSG:3059: a 1 m DTM rendered on that
# assumption matched LGIA's published 20 m product to about 0.2 m over 40
# sampled points. Downstream must assert 3059; nothing here can read it.
#
# DO NOT DATE TILES FROM GPS TIME. Of 24 tiles sampled, 8 store GPS week
# seconds, and 2 more declare Adjusted Standard GPS Time in the global encoding
# while storing week seconds anyway. Adding 1e9 to a week-seconds value lands
# on 2011-09-14, which looks like a plausible flight date and is not one.
# Acquisition is 2015-2019 where it can be read at all.
#
# SEVERAL ROOTS, FILLED IN TURN, because 2.4 TB does not fit on one drive here.
# Each sheet goes to the first root still above $FLOOR_GB, and the run exits
# cleanly once every mounted root is at its floor.
#
# AN UNMOUNTED ROOT IS SKIPPED, NEVER CREATED. /run/media is a tmpfs, so a
# plain mkdir on an absent drive would succeed and put the download in RAM.
# Skipping also hides every tile that drive holds, so those get fetched again
# -- hence the warning rather than silence.
#
# A SHEET CAN STRADDLE TWO ROOTS ACROSS RUNS, though never within one, where
# the root is chosen once per sheet before its tiles start. An interrupted run,
# or a later retry of a tile that failed, puts the remainder wherever the floor
# check points that time. Harmless downstream, except that `laz2geotiff index`
# takes ONE directory: index each root separately and merge the bbox tables
# (sqlite ATTACH) before rendering.
#
# PARALLEL 4, measured: 34 MB/s on one stream, 80 MB/s on four, and back to
# 34 MB/s on eight. TRANSFER COMPRESSION IS NOT AVAILABLE -- the store answers
# Accept-Encoding with no Content-Encoding and the same byte count either way,
# so the 15 TB crosses the wire whole.
#
# Run via:
#   nu ~/fm/freemap-outdoor-map/scripts/download-lv.nu

# ── Configuration ─────────────────────────────────────────────────────────────

# Filled in this order; each holds its tiles under <root>/laz/<sheet>/.
const ROOTS = [
    "/run/media/martin/14TB/lv"
    "/run/media/martin/18TB/lv"
]
const INDEX    = "/run/media/martin/14TB/lv/LGIA_OpenData_las_saites.txt"
const LIST_URL = "https://s3.storage.pub.lvdc.gov.lv/lgia-opendata/las/LGIA_OpenData_las_saites.txt"
const LASZIP   = "/home/martin/fm/LAStools/bin/laszip"
const PARALLEL = 4
const RETRIES  = 3
const FLOOR_GB = 60        # stop with this much left, so no drive ever fills

# ── Helpers ───────────────────────────────────────────────────────────────────

def free-gb [root: string]: nothing -> int {
    let out = (^df -B1G --output=avail $root | lines | last | str trim)
    ($out | into int)
}

# The drive is the root's parent, which is what udisks mounts.
def drive-mounted [root: string]: nothing -> bool {
    (do { ^findmnt -rn --mountpoint ($root | path dirname) } | complete).exit_code == 0
}

# First root still above the floor; null when they are all full.
def pick-root [roots: list<string>]: nothing -> any {
    for r in $roots {
        if (free-gb $r) >= $FLOOR_GB { return $r }
    }
    null
}

# One tile: fetch whole, compress, drop the .las. A partial download is
# discarded, never resumed -- a killed curl can leave the right byte count
# around a gap, and `curl -C -` would then append good data after it.
def get-tile [url: string, laz_dir: string, sheet: string, stem: string]: nothing -> string {
    let dir  = $"($laz_dir)/($sheet)"
    let laz  = $"($dir)/($stem).laz"
    let las  = $"($dir)/($stem).las"
    let part = $"($dir)/($stem).laz.part"

    if ($laz | path exists) and ((ls -l $laz | get 0.size | into int) > 0) {
        return "skip"
    }

    mkdir $dir
    for attempt in 1..$RETRIES {
        rm -f $las $part
        let got = (
            do { (curl -sS -L --fail --retry 4 --retry-delay 5 --retry-all-errors
                    --max-time 3600 -o $las $url) } | complete
        )
        if $got.exit_code != 0 { continue }

        let zipped = (do { ^$LASZIP -i $las -o $part } | complete)
        rm -f $las
        if $zipped.exit_code == 0 and ($part | path exists) and ((ls -l $part | get 0.size | into int) > 0) {
            mv $part $laz          # only now does a complete .laz exist
            return "ok"
        }
        rm -f $part
    }
    rm -f $las $part
    "fail"
}

# ── Roots ─────────────────────────────────────────────────────────────────────

let roots   = ($ROOTS | where {|r| drive-mounted $r })
let missing = ($ROOTS | where {|r| not (drive-mounted $r) })

if ($missing | is-not-empty) {
    print "==> WARNING: these roots are not mounted and will be SKIPPED:"
    for r in $missing { print $"      ($r)" }
    print "    Any tiles they already hold are invisible and will be fetched again."
}
if ($roots | is-empty) {
    error make {msg: $"none of ($ROOTS | length) configured roots is mounted"}
}
for r in $roots { mkdir $"($r)/laz" }

# ── Index ─────────────────────────────────────────────────────────────────────

if not ($INDEX | path exists) {
    print $"==> fetching the tile list to ($INDEX)"
    (curl -sS -L --fail --max-time 300 -o $INDEX $LIST_URL)
}

let urls = (open --raw $INDEX | lines | each {|l| $l | str trim } | where {|l| ($l | str length) > 0 })
print $"==> ($urls | length) tiles in the list"

# Sheet is the directory component of the URL; stem is the file name without
# its extension. Sorted so sheets complete in order.
let tiles = (
    $urls
      | each {|u|
            let parts = ($u | split row "/")
            {url: $u, sheet: ($parts | get (($parts | length) - 2)), stem: ($parts | last | str replace ".las" "")}
        }
      | sort-by sheet stem
)
print $"==> ($tiles | group-by sheet | columns | length) map sheets"

let have = (
    $roots | each {|r| glob $"($r)/laz/*/*.laz" } | flatten | each {|f| $f | path parse | get stem }
)
let pending = ($tiles | where {|t| $t.stem not-in $have })
print $"==> ($have | length) tiles already stored, ($pending | length) to fetch"
for r in $roots { print $"      ($r): (free-gb $r) GB free" }
print $"==> stopping at ($FLOOR_GB) GB on every root"

if ($pending | is-empty) {
    print "==> Nothing to do."
    exit 0
}

# ── Fetch ─────────────────────────────────────────────────────────────────────

mut done_n = 0
mut failed = []
let total = ($pending | length)

let by_sheet = ($pending | group-by sheet)
mut stopped = false

for sheet in ($by_sheet | columns | sort) {
    if $stopped { continue }

    let root = (pick-root $roots)
    if $root == null {
        print $"==> STOPPING: every mounted root is at the ($FLOOR_GB) GB floor."
        for r in $roots { print $"      ($r): (free-gb $r) GB free" }
        print "    Free some space and re-run; stored tiles are skipped."
        $stopped = true
        continue
    }
    let laz_dir = $"($root)/laz"

    let st = ($by_sheet | get $sheet)
    let res = ($st | par-each -t $PARALLEL {|t| {stem: $t.stem, r: (get-tile $t.url $laz_dir $t.sheet $t.stem)} })
    $done_n = $done_n + ($st | length)
    $failed = ($failed | append ($res | where r == "fail" | get stem))

    let pct = ($done_n * 100.0 / $total | math round --precision 2)
    print $"    sheet ($sheet): ($st | length) tiles  ->  ($done_n)/($total) \(($pct)%\)  ($root) (free-gb $root) GB free  failures ($failed | length)"
}

print ""
print $"==> stored: ($roots | each {|r| glob $"($r)/laz/*/*.laz" } | flatten | length) tiles"
if ($failed | is-not-empty) {
    print $"==> ($failed | length) tiles failed; re-run to retry them:"
    $failed | first 20 | each {|s| print $"    ($s)" }
}
for r in $roots { print $"==> ($r) now has (free-gb $r) GB free" }
