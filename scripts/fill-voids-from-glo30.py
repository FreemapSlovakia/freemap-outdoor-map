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
window rather than allocating the whole grid.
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


def main():
    p = argparse.ArgumentParser()
    p.add_argument("target", help="raster with voids (modified in place via a copy)")
    p.add_argument("donor", help="gap-free raster on the SAME grid")
    p.add_argument("out")
    p.add_argument("--min-valid-frac", type=float, default=0.02,
                   help="skip a patch whose padded window is emptier than this")
    p.add_argument("--min-area", type=int, default=50,
                   help="patches smaller than this are left for gdal_fillnodata")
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

    # Void mask for the whole grid, one row-block at a time (bool, ~1 bit/px).
    # Only where the donor has a value, which is what makes a void fillable.
    # Both rasters carry the same country cutline, so that also drops the
    # exterior — one component spanning the grid, 96% of Bosnia's void area and
    # 6 GB of float64 to read, for ground that has to stay nodata.
    print(f"scanning {W}x{H} for fillable voids", flush=True)
    dnodata = dband.GetNoDataValue()
    void = np.zeros((H, W), dtype=bool)
    step = 2048
    for y in range(0, H, step):
        h = min(step, H - y)
        arr = tband.ReadAsArray(0, y, W, h)
        m = ~np.isfinite(arr)
        if nodata is not None and np.isfinite(nodata):
            m |= arr == nodata
        don = dband.ReadAsArray(0, y, W, h)
        d = np.isfinite(don)
        if dnodata is not None and np.isfinite(dnodata):
            d &= don != dnodata
        void[y:y + h] = m & d

    n_void = int(void.sum())
    print(f"fillable void pixels: {n_void} ({100 * n_void / (W * H):.3f}%)", flush=True)
    if n_void == 0:
        print("nothing to fill")
        return

    lab, n = ndi.label(void)
    sizes = np.bincount(lab.ravel())
    big = int((sizes[1:] >= a.min_area).sum())
    print(f"{n} void patches, {big} at or above {a.min_area} px "
          f"({100 * sizes[1:][sizes[1:] >= a.min_area].sum() / max(n_void, 1):.1f}% of the void area)",
          flush=True)
    objs = ndi.find_objects(lab)

    # Speckle is cheaper and no worse left to the shading pipeline's own
    # gdal_fillnodata pass: interpolating a handful of pixels inward from their
    # own rim is exactly the case that pass handles well, and solving all 120k
    # of them here costs hours for a few percent of the void area.
    # A patch is solved dense over its padded box, so sprawl costs far more
    # than the void it holds: one Bulgarian component spreads 1.9 Mpx of void
    # across 182 Mpx of box, 2.7 GB of float64 per thread. Water and thin
    # sprawl are gdal_fillnodata's own case, so they go over with the speckle.
    def padded_box(sl):
        y0 = max(0, sl[0].start - PAD)
        y1 = min(H, sl[0].stop + PAD)
        x0 = max(0, sl[1].start - PAD)
        x1 = min(W, sl[1].stop + PAD)
        return (y1 - y0) * (x1 - x0)

    todo, sprawling = [], 0
    for i, sl in enumerate(objs, start=1):
        if sl is None or sizes[i] < a.min_area:
            continue
        if padded_box(sl) > a.max_box:
            sprawling += 1
            continue
        todo.append((i, sl))
    left = n - len(todo)
    print(f"solving {len(todo)}, leaving {left} to gdal_fillnodata "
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

    def work(item):
        i, sl = item
        y0 = max(0, sl[0].start - PAD)
        y1 = min(H, sl[0].stop + PAD)
        x0 = max(0, sl[1].start - PAD)
        x1 = min(W, sl[1].stop + PAD)
        # void is already in memory, so rejecting on it first saves the two
        # float64 reads below for a window that would be thrown away anyway.
        vmask = ~void[y0:y1, x0:x1]
        if vmask.mean() < a.min_valid_frac:
            return None
        tb, db = handles()
        tgt = tb.ReadAsArray(x0, y0, x1 - x0, y1 - y0).astype(np.float64)
        don = db.ReadAsArray(x0, y0, x1 - x0, y1 - y0).astype(np.float64)
        if not np.isfinite(don).all():
            return None
        filled = solve_patch(tgt, don, vmask)
        if filled is None:
            return None
        # Hand back only this patch's own bounding box and its own mask. The
        # padded window overlaps NEIGHBOURING voids, and writing the window
        # wholesale put their still-NaN pixels back over fills already done —
        # which silently undid about half the work before this was caught.
        py0, py1 = sl[0].start, sl[0].stop
        px0, px1 = sl[1].start, sl[1].stop
        sub = filled[py0 - y0:py1 - y0, px0 - x0:px1 - x0]
        mask = lab[py0:py1, px0:px1] == i
        return px0, py0, sub, mask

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
    print(f"filled {done} patches, skipped {skipped}, left {left} to gdal_fillnodata", flush=True)


if __name__ == "__main__":
    main()
