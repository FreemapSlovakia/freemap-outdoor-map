#!/usr/bin/env python3
"""Fill a DTM's voids from a second DTM, re-levelled so no step shows at the rim.

GEM-15's holes are mostly lakes and steep shadow, where stereo finds no ground.
gdal_fillnodata interpolates inward from the rim and smears a 25 ha hole flat;
measured against lidar inside Retezat's voids it lands at 10.54 m RMSE against
6.30 m for this. The gain is that the donor supplies the SHAPE and only the
level is borrowed from the rim:

    fill = donor + laplace_solve(target - donor, boundary = rim values)

The solved difference equals the real one at every rim pixel, so the join is
continuous by construction, while inside the void the surface is the donor's
relief shifted onto the target's datum. That also absorbs the vertical-datum
offset between the two sources, so EGM96 against EGM2008 needs no handling.

Voids are sparse, so each connected component is solved in its own padded
window rather than allocating the whole grid. The components themselves are
found by streaming row blocks and stitching the pieces that meet at a block
seam, because a whole-grid bool mask plus int32 labels cost 5 bytes a pixel:
9.7 GB for Romania, 18 GB for Greece, 40 GB for Egypt.
"""

import argparse
import concurrent.futures as cf
import sys
import threading

import numpy as np
import scipy.ndimage as ndi
from osgeo import gdal

gdal.UseExceptions()

PAD = 96          # px of valid rim to anchor the solve against; 24 measurably underperformed
ITERS = 600       # sweeps; a 3x3 stencil propagates ~1 px per sweep
COARSE = 256      # solve at or below this size, then prolong
SCAN_PX = 64_000_000   # row-block budget for the scan, in pixels

# The seam stitch unions same-column pixels only, so the scan and the per-patch
# relabel must both use 4-connectivity or a component touching diagonally
# across a block boundary would be split and solved twice, once from each side.
STRUCT = ndi.generate_binary_structure(2, 1)


def read_band(path, update=False):
    # The dataset is returned and held: a freed dataset invalidates its bands,
    # and the band alone then throws on the next read.
    ds = gdal.Open(path, gdal.GA_Update if update else gdal.GA_ReadOnly)
    band = ds.GetRasterBand(1)
    return ds, band


def _relax(d, valid, iters):
    idx = ndi.distance_transform_edt(~valid, return_distances=False, return_indices=True)
    f = np.where(valid, d, d[tuple(idx)])
    for _ in range(iters):
        f = np.where(valid, d, ndi.uniform_filter(f, size=3, mode="nearest"))
    return f


def solve_patch(tgt, don, valid):
    """Laplace-solve (tgt - don) across the void with the rim values held fixed.

    Solved on a coarsened grid when the patch is large and prolonged back.
    A 3x3 stencil moves information about one pixel per sweep, so relaxing
    Balaton (~1500 px across) at full resolution would need ~10^6 sweeps; at
    256 px it needs hundreds. The difference field is smooth by construction —
    it is two DEMs of the same ground — so nothing of interest lives in the
    detail the coarsening drops.
    """
    d = tgt - don
    if not valid.any() or not np.isfinite(d[valid]).any():
        return None
    d = np.where(np.isfinite(d), d, 0.0)

    k = max(1, int(np.ceil(max(d.shape) / COARSE)))
    if k == 1:
        f = _relax(d, valid, ITERS)
    else:
        # Coarsen by block mean over valid pixels only, so void cells never
        # pull the boundary condition toward zero.
        h = (d.shape[0] // k) * k
        w = (d.shape[1] // k) * k
        dv = np.where(valid, d, 0.0)[:h, :w].reshape(h // k, k, w // k, k)
        vv = valid[:h, :w].reshape(h // k, k, w // k, k)
        cnt = vv.sum(axis=(1, 3))
        cd = np.divide(dv.sum(axis=(1, 3)), np.maximum(cnt, 1))
        cvalid = cnt > 0
        if not cvalid.any():
            return None
        cf = _relax(cd, cvalid, ITERS)
        f = ndi.zoom(cf, (d.shape[0] / cf.shape[0], d.shape[1] / cf.shape[1]), order=1)
        f = np.where(valid, d, f[: d.shape[0], : d.shape[1]])
    return don + f


class DSU:
    """Union-find over 1-based component ids; 0 stays background."""

    def __init__(self):
        self.p = [0]

    def add(self, k):
        first = len(self.p)
        self.p.extend(range(first, first + k))
        return first

    def find(self, a):
        p = self.p
        r = a
        while p[r] != r:
            r = p[r]
        while p[a] != r:
            p[a], a = r, p[a]
        return r

    def union(self, a, b):
        ra, rb = self.find(a), self.find(b)
        if ra != rb:
            self.p[max(ra, rb)] = min(ra, rb)


def void_rows(tband, dband, W, y, h, nodata, dnodata):
    """Fillable voids in a row block: no value in the target, a value in the donor.

    The donor condition is what makes a void fillable, and it also drops the
    cutline exterior — one component spanning the grid, 96% of Bosnia's void
    area, for ground that has to stay nodata.
    """
    tgt = tband.ReadAsArray(0, y, W, h)
    m = ~np.isfinite(tgt)
    if nodata is not None and np.isfinite(nodata):
        m |= tgt == nodata
    don = dband.ReadAsArray(0, y, W, h)
    d = np.isfinite(don)
    if dnodata is not None and np.isfinite(dnodata):
        d &= don != dnodata
    return m & d


def scan_components(tband, dband, W, H, nodata, dnodata, min_area):
    """Find every fillable void component without holding anything grid-sized.

    Each row block is labelled on its own and the pieces that meet at a seam
    are unioned, so the peak is one block's worth of mask and labels plus a
    row of per-component bookkeeping.

    Returns (fillable void pixels, [(size, y0, y1, x0, x1, seed_y, seed_x), ...]).
    """
    block = max(64, min(4096, SCAN_PX // max(W, 1)))
    print(f"scanning {W}x{H} for fillable voids in {block}-row blocks", flush=True)

    dsu = DSU()
    sizes, boxes, seeds = [], [], []
    n_void = 0
    prev_void = prev_lab = None

    for y in range(0, H, block):
        h = min(block, H - y)
        void = void_rows(tband, dband, W, y, h, nodata, dnodata)
        n_void += int(void.sum())

        lab, nloc = ndi.label(void, structure=STRUCT)
        if nloc:
            cnt = np.bincount(lab.ravel(), minlength=nloc + 1)
            # Speckle below min_area is left to gdal_fillnodata, so it is
            # dropped here rather than carried through the stitch. A component
            # touching either edge row is kept whatever its size: the rest of
            # it lives in the neighbouring block, and the seam stitch below
            # relies on every label it meets there still existing.
            keep = cnt[1:] >= min_area
            edge = np.union1d(np.unique(lab[0]), np.unique(lab[h - 1]))
            edge = edge[edge > 0]
            keep[edge - 1] = True

            kept = np.nonzero(keep)[0] + 1
            base = dsu.add(kept.size)
            remap = np.zeros(nloc + 1, dtype=np.int32)
            remap[kept] = np.arange(base, base + kept.size, dtype=np.int32)
            lab = remap[lab]

            ys, xs = np.nonzero(lab)
            loc = lab[ys, xs] - base
            order = np.argsort(loc, kind="stable")
            loc, ys, xs = loc[order], ys[order], xs[order]
            st = np.searchsorted(loc, np.arange(kept.size))
            sizes.append(cnt[kept].astype(np.int64))
            boxes.append(np.stack([
                np.minimum.reduceat(ys, st) + y,
                np.maximum.reduceat(ys, st) + y + 1,
                np.minimum.reduceat(xs, st),
                np.maximum.reduceat(xs, st) + 1,
            ], axis=1).astype(np.int64))
            seeds.append(np.stack([ys[st] + y, xs[st]], axis=1).astype(np.int64))
        else:
            lab = np.zeros((h, W), dtype=np.int32)

        if prev_void is not None:
            cols = np.nonzero(prev_void & void[0])[0]
            if cols.size:
                for ga, gb in np.unique(
                        np.stack([prev_lab[cols], lab[0][cols]], axis=1), axis=0):
                    dsu.union(int(ga), int(gb))
        prev_void = void[h - 1].copy()
        prev_lab = lab[h - 1].copy()

    if not sizes:
        return n_void, []

    size = np.concatenate(sizes)
    box = np.concatenate(boxes)
    seed = np.concatenate(seeds)
    root = np.fromiter((dsu.find(i) for i in range(1, size.size + 1)),
                       dtype=np.int64, count=size.size)

    _, inv = np.unique(root, return_inverse=True)
    o = np.argsort(inv, kind="stable")
    st = np.searchsorted(inv[o], np.arange(inv.max() + 1))
    tot = np.add.reduceat(size[o], st)
    gy0 = np.minimum.reduceat(box[o, 0], st)
    gy1 = np.maximum.reduceat(box[o, 1], st)
    gx0 = np.minimum.reduceat(box[o, 2], st)
    gx1 = np.maximum.reduceat(box[o, 3], st)
    gseed = seed[o][st]

    comps = [(int(tot[i]), int(gy0[i]), int(gy1[i]), int(gx0[i]), int(gx1[i]),
              int(gseed[i, 0]), int(gseed[i, 1]))
             for i in np.nonzero(tot >= min_area)[0]]
    return n_void, comps


def main():
    p = argparse.ArgumentParser()
    p.add_argument("target", help="raster with voids (modified in place via a copy)")
    p.add_argument("donor", help="gap-free raster on the SAME grid")
    p.add_argument("out")
    p.add_argument("--min-valid-frac", type=float, default=0.02,
                   help="skip a patch whose padded window is emptier than this")
    p.add_argument("--min-area", type=int, default=50,
                   help="patches smaller than this are left for gdal_fillnodata")
    # TODO the real limit is threads * box * 16 bytes fitting in RAM, so a memory
    # budget would derive this instead of fixing it. 8 Mpx is Bulgaria's worst
    # case and costs Serbia 36% of its fillable void area, which solved fine
    # uncapped; raise it per country until that is derived.
    p.add_argument("--max-box", type=int, default=8_000_000,
                   help="skip a patch whose padded bounding box exceeds this many px")
    p.add_argument("--threads", type=int, default=12,
                   help="patch workers; the work is VRT-read bound")
    a = p.parse_args()

    tds, tband = read_band(a.target)
    dds, dband = read_band(a.donor)
    if (tds.RasterXSize, tds.RasterYSize) != (dds.RasterXSize, dds.RasterYSize):
        sys.exit("target and donor are not on the same grid")

    gdal.GetDriverByName("GTiff").CreateCopy(
        a.out, tds, 0,
        options=["COMPRESS=ZSTD", "TILED=YES", "BIGTIFF=YES", "NUM_THREADS=ALL_CPUS"],
    )
    ods, oband = read_band(a.out, update=True)

    W, H = tds.RasterXSize, tds.RasterYSize
    nodata = tband.GetNoDataValue()
    dnodata = dband.GetNoDataValue()

    n_void, comps = scan_components(tband, dband, W, H, nodata, dnodata, a.min_area)
    print(f"fillable void pixels: {n_void} ({100 * n_void / (W * H):.3f}%)", flush=True)
    if not comps:
        print("nothing to fill")
        return
    print(f"{len(comps)} components at or above {a.min_area} px "
          f"({100 * sum(c[0] for c in comps) / max(n_void, 1):.1f}% of the void area)",
          flush=True)

    # A patch is solved dense over its padded box, so sprawl costs far more
    # than the void it holds: one Bulgarian component spreads 1.9 Mpx of void
    # across 182 Mpx of box, 2.7 GB of float64 per thread. Water and thin
    # sprawl are gdal_fillnodata's own case, so they go over with the speckle.
    def padded_box(c):
        y0 = max(0, c[1] - PAD)
        y1 = min(H, c[2] + PAD)
        x0 = max(0, c[3] - PAD)
        x1 = min(W, c[4] + PAD)
        return (y1 - y0) * (x1 - x0)

    todo = [c for c in comps if padded_box(c) <= a.max_box]
    sprawling = len(comps) - len(todo)
    print(f"solving {len(todo)}, leaving the rest to gdal_fillnodata "
          f"({sprawling} too sprawling to solve densely)", flush=True)

    # Reads from the two VRTs dominate — each one fans out over 36 tiles — so
    # the work is I/O bound and threads earn their keep. Each thread opens its
    # own handles because a GDAL dataset must not be shared across threads;
    # only the parent writes, so the output needs no locking of its own.
    local = threading.local()

    def handles():
        if not hasattr(local, "t"):
            local.t = read_band(a.target)
            local.d = read_band(a.donor)
        return local.t[1], local.d[1]

    def work(c):
        _, by0, by1, bx0, bx1, sy, sx = c
        y0 = max(0, by0 - PAD)
        y1 = min(H, by1 + PAD)
        x0 = max(0, bx0 - PAD)
        x1 = min(W, bx1 + PAD)
        tb, db = handles()
        tgt = tb.ReadAsArray(x0, y0, x1 - x0, y1 - y0).astype(np.float64)
        don = db.ReadAsArray(x0, y0, x1 - x0, y1 - y0).astype(np.float64)
        if not np.isfinite(don).all():
            return None
        void = ~np.isfinite(tgt)
        if nodata is not None and np.isfinite(nodata):
            void |= tgt == nodata
        valid = ~void
        # Checked after the reads, not before: the grid-wide void mask that used
        # to answer this for free is no longer held.
        if valid.mean() < a.min_valid_frac:
            return None
        labw, _ = ndi.label(void, structure=STRUCT)
        filled = solve_patch(tgt, don, valid)
        if filled is None:
            return None
        # Hand back only this patch's own bounding box and its own mask. The
        # padded window overlaps NEIGHBOURING voids, and writing the window
        # wholesale put their still-NaN pixels back over fills already done —
        # which silently undid about half the work before this was caught.
        ys, xs = slice(by0 - y0, by1 - y0), slice(bx0 - x0, bx1 - x0)
        return bx0, by0, filled[ys, xs], labw[ys, xs] == labw[sy - y0, sx - x0]

    done = skipped = 0
    with cf.ThreadPoolExecutor(max_workers=a.threads) as pool:
        for res in pool.map(work, todo):
            if res is None:
                skipped += 1
                continue
            x0, y0, sub, mask = res
            h, w = sub.shape
            cur = oband.ReadAsArray(x0, y0, w, h).astype(np.float64)
            cur[mask] = sub[mask]
            oband.WriteArray(cur.astype(np.float32), x0, y0)
            done += 1
            if done % 500 == 0:
                print(f"  {done}/{len(todo)} solved", flush=True)

    oband.FlushCache()
    ods = None
    print(f"filled {done} patches, skipped {skipped}", flush=True)


if __name__ == "__main__":
    main()
