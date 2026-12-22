#!/usr/bin/env python3
"""Generates the Explosive Sandbox app icon layers and the Icon Composer document.

    python3 assets/icon/build.py        # needs numpy only

Geometry is expressed in the concept's own pixels (a 1254 px canvas whose tile
starts at 133,126) and mapped to the 1024 px Icon Composer canvas on output.
The tile shape and its drop shadow are left to the system. The glass edge is ours: it
follows the system mask and refracts the artwork, so the burst reads as contained.

readme-light.png and readme-dark.png are not written here: they are the Default and Dark
macOS renditions exported from Icon Composer, converted to sRGB and resized to 384 px.
"""
import json, math, struct, zlib
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
import numpy as np

HERE = Path(__file__).resolve().parent
SIZE = 1024
OX, OY, K = 133.0, 126.0, 1024 / 975.5
NAT = lambda p: ((p[0] - OX) * K, (p[1] - OY) * K)

# ---------------------------------------------------------------- geometry
C = (627, 612)
TIPS = [(866, 260), (986, 560), (931, 925), (454, 953), (247, 763), (271, 424), (509, 300)]
# VALLEYS[i] sits between TIPS[i] and TIPS[i+1].
VALLEYS = [(815, 500), (845, 690), (640, 822), (456, 784), (390, 600), (490, 457), (650, 413)]


def star(val, r=11.0, widen=0.0):
    """Closed list of cubic segments: concave flanks joined by rounded tips."""
    n, seg = len(TIPS), []

    def foot(t, v):
        a = np.subtract(t, C); u = a / np.hypot(*a); w = np.array([-u[1], u[0]])
        s = 1 if np.dot(np.subtract(v, t), w) > 0 else -1
        return np.array(t) - u * r + w * r * s

    flank = []
    for i in range(n):
        a, b, v = TIPS[i], TIPS[(i + 1) % n], np.array(val[i], float)
        A, B = foot(a, v), foot(b, v)
        c = (v - (A + B) / 8) * 4 / 3
        flank.append((A, c - (B - A) * widen, c + (B - A) * widen, B, b))
    for i, (A, c1, c2, B, b) in enumerate(flank):
        seg.append((A, c1, c2, B))
        nx = flank[(i + 1) % n][0]
        a = np.subtract(b, C); u = a / np.hypot(*a) * r * 1.33
        seg.append((B, B + u, nx + u, nx))
    return seg


def svg_path(seg):
    f = lambda p: "%.2f %.2f" % NAT(p)
    return "M" + f(seg[0][0]) + "".join(f"C{f(b)} {f(c)} {f(d)}" for _, b, c, d in seg) + "Z"


def signed_distance(P, seg, steps=36):
    """Distance to the outline, negative inside. Split in tiles: numpy releases the GIL."""
    if len(P) > 40000:
        with ThreadPoolExecutor() as pool:
            return np.concatenate(list(pool.map(lambda q: signed_distance(q, seg, steps), np.array_split(P, 64))))
    t = np.linspace(0, 1, steps, endpoint=False)[:, None]
    poly = np.concatenate([(1-t)**3*a + 3*(1-t)**2*t*b + 3*(1-t)*t*t*c + t**3*d for a, b, c, d in seg])
    A, B = poly.astype(np.float32), np.roll(poly, -1, 0).astype(np.float32)
    keep = np.hypot(*(B - A).T) > 1e-4; A, B = A[keep], B[keep]
    P = P.astype(np.float32)
    best = np.full(len(P), 1e12, np.float32); inside = np.zeros(len(P), bool)
    for a, b in zip(A, B):
        e = b - a; q = P - a
        h = np.clip((q @ e) / (e @ e), 0, 1)
        d = q - h[:, None] * e
        np.minimum(best, (d * d).sum(1), out=best)
        x = (a[1] > P[:, 1]) != (b[1] > P[:, 1])
        if x.any():
            inside[x] ^= P[x, 0] < (b[0]-a[0]) * (P[x, 1]-a[1]) / (b[1]-a[1]) + a[0]
    return np.where(inside, -1, 1) * np.sqrt(best)


star_sd = lambda P: signed_distance(P, star(VALLEYS))


def curve(P, pts, axis=0):
    """Signed offset from a smooth monotone curve through pts (positive = greater coordinate)."""
    pts = np.array(pts, float); x, y = pts[:, axis], pts[:, 1 - axis]
    h = np.diff(x); s = np.diff(y) / h
    m = np.concatenate([[s[0]], (s[:-1] + s[1:]) / 2, [s[-1]]])
    q = P[:, axis]; i = np.clip(np.searchsorted(x, q) - 1, 0, len(h) - 1)
    t = (q - x[i]) / h[i]; tc = np.clip(t, 0, 1)
    v = ((1+2*tc)*(1-tc)**2*y[i] + tc*(1-tc)**2*h[i]*m[i] + tc*tc*(3-2*tc)*y[i+1] - tc*tc*(1-tc)*h[i]*m[i+1])
    v = v + np.where(t < 0, t*h[i]*m[0], 0) + np.where(t > 1, (t-1)*h[i]*m[-1], 0)
    return P[:, 1 - axis] - v


def regions(P):
    """The overlapping sheets of glass inside the tile, as signed distances (positive = inside)."""
    arc = -curve(P, [(170, 520), (210, 425), (290, 330), (400, 262), (560, 215), (740, 203), (940, 206), (1100, 215)])
    wave = curve(P, [(130, 1085), (350, 1022), (560, 968), (740, 902), (900, 805), (1010, 716), (1108, 666)])
    left = curve(P, [(945, 100), (932, 185), (902, 250), (894, 360), (862, 480), (850, 600)], axis=1)
    floor = -curve(P, [(800, 482), (880, 477), (960, 448), (1060, 380), (1120, 325)])
    pane = np.minimum(left, floor)
    arc = np.minimum(arc, -pane)
    base = np.minimum(np.minimum(-arc, -wave), -pane)
    return {"base": base, "arc": arc, "wave": wave, "pane": pane}


# ---------------------------------------------------------------- colour
lin = lambda c: np.where(c <= .04045, c / 12.92, ((c + .055) / 1.055) ** 2.4)
enc = lambda c: np.where(c <= .0031308, c * 12.92, 1.055 * np.clip(c, 1e-9, None) ** (1 / 2.4) - .055)
rgb = lambda h: np.array([int(h[i:i+2], 16) / 255 for i in (0, 2, 4)])
step = lambda a, b, x: (lambda t: t * t * (3 - 2 * t))(np.clip((x - a) / (b - a), 0, 1))
mix = lambda a, b, t: a + (b - a) * np.asarray(t)[..., None]


def field(P, knots, sigma=40.0):
    """Scattered colours blended into a smooth field."""
    num = np.zeros((len(P), 3)); den = np.zeros(len(P))
    for x, y, h in knots:
        d2 = (P[:, 0] - x) ** 2 + (P[:, 1] - y) ** 2
        w = np.exp(-d2 / (2 * sigma ** 2)) + .06 * np.exp(-d2 / (2 * (2.6 * sigma) ** 2)) + 1e-4 / (1 + d2 / 4000) ** 3
        num += w[:, None] * rgb(h); den += w
    return num / den[:, None]


def ramp(x, stops):
    xs = [s[0] for s in stops]; cs = np.array([rgb(s[1]) for s in stops])
    return np.stack([np.interp(x, xs, cs[:, i]) for i in range(3)], -1)


def write_png(path, colour, alpha=None):
    a = np.ones(len(colour)) if alpha is None else alpha
    px = np.concatenate([colour, a[:, None]], 1)
    noise = np.random.default_rng(7).random((len(px), 1)) - .5          # dither, avoids banding
    px[:, :3] += noise / 255
    px = (np.clip(px, 0, 1) * 255 + .5).astype(np.uint8)
    if alpha is None:
        px = px[:, :3]
    else:
        px[px[:, 3] == 0] = 0                                           # unseen pixels would only store noise
    n = px.shape[1]; rows = px.reshape(SIZE, SIZE * n).astype(int)
    left, up, corner = (np.zeros_like(rows) for _ in range(3))
    left[:, n:] = rows[:, :-n]; up[1:] = rows[:-1]; corner[1:, n:] = rows[:-1, :-n]
    p = left + up - corner; da, db, dc = abs(p - left), abs(p - up), abs(p - corner)
    paeth = np.where((da <= db) & (da <= dc), left, np.where(db <= dc, up, corner))
    tried = np.stack([rows, rows - left, rows - up, rows - (left + up) // 2, rows - paeth]).astype(np.uint8)
    best = np.abs(tried.astype(np.int8).astype(int)).sum(2).argmin(0)   # the PNG filter that leaves least, row by row
    packed = lambda k: zlib.compress(np.concatenate([k[:, None].astype(np.uint8), tried[k, np.arange(SIZE)]], 1).tobytes(), 9)
    data = min(packed(best), packed(np.zeros(SIZE, int)), key=len)
    chunk = lambda t, d: struct.pack(">I", len(d)) + t + d + struct.pack(">I", zlib.crc32(t + d))
    path.write_bytes(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", SIZE, SIZE, 8, 2 if n == 3 else 6, 0, 0, 0))
                     + chunk(b"sRGB", b"\0") + chunk(b"IDAT", data) + chunk(b"IEND", b""))


# ---------------------------------------------------------------- layers
def backdrop(P, palette, sd):
    reg = regions(P); out = field(P, palette["base"], 44)
    for name in ("arc", "pane", "wave"):
        # a sheet is a reflection, not a cut-out: a soft lip, then most of its colour arrives with depth
        d = reg[name]
        fade = {"arc": 95 * step(400, 190, P[:, 0]), "pane": 45 * step(330, 480, P[:, 1]) * step(960, 880, P[:, 0]),
                "wave": 70 * step(520, 260, P[:, 0])}[name] + 2.2
        depth = {"arc": 95, "pane": 120, "wave": 150}[name]
        lip = {"arc": .42, "pane": .40, "wave": .42}[name]
        cover = step(-fade, fade, d) * (lip + (1 - lip) * step(0, depth, d))
        out = mix(out, field(P, palette[name], 40), cover)
    # the lip catches light on the lit side only, wide and soft with a fine core
    d = reg["wave"]; along = step(330, 700, P[:, 0]) * (1 - .55 * step(760, 860, P[:, 0]) + .55 * step(900, 1060, P[:, 0]))
    out = mix(out, rgb("ffc48c"), along * (d > -4) * (.22 * np.exp(-np.abs(d) / 16) + .26 * np.exp(-(d / 1.8) ** 2)))
    # the glass darkens to ember red around the burst, away from the upper-left light
    away = step(-260, 240, (P[:, 0] - C[0]) * .5 + (P[:, 1] - C[1]))
    ember = np.exp(-np.clip(sd, 0, None) / 62) * (.20 + .52 * away) * (1 - .75 * step(-40, 60, reg["wave"]))
    out = mix(out, rgb("8a1604"), ember)
    # and glows where the burst's light leaves it
    halo = np.exp(-np.clip(sd, 0, None) / 20)
    out = 1 - (1 - out) * (1 - halo[:, None] * rgb("ff5a1c") * .34)
    # keep the corners coloured: near-white would erase the tile on a light desktop
    grey = (out @ [.3, .59, .11])[:, None]
    hot = step(.80, 1, grey[:, 0])[:, None]
    return np.clip(grey + (out - grey) * (1.14 + .75 * hot), 0, 1) * (1 - .07 * hot)


# Each petal is a sheet folded over the light between two tips. apex: where the fold comes
# closest to the heart; reach: how far each end leans off the tip's axis; back to front.
PETALS = [  # valley, apex, (reach at the first tip, at the second), widen, (softness of the edge at each)
    (5, (512, 496), (6, 4), .10, (6, 6)), (6, (640, 512), (4, 6), .10, (6, 6)),
    (4, (524, 602), (40, 4), .12, (46, 1)), (0, (686, 566), (14, 13), .13, (12, 30)),
    (3, (560, 677), (-6, 2), .17, (20, 1)), (1, (704, 690), (4, -8), .18, (1, 14)), (2, (637, 715), (5, 3), .015, (3, 1))]


def petal_sd(P, valley, apex, reach, widen, _):
    """Distance to a petal, negative inside; the sheet runs out past the outline."""
    a, b = (np.array(TIPS[(valley + k) % 7], float) for k in (0, 1)); v = np.array(apex, float); c = np.array(C, float)

    def lean(t, o):
        u = (t - c) / np.hypot(*(t - c)); w = np.array([-u[1], u[0]])
        return t + w * o * (1 if (v - t) @ w > 0 else -1), u
    (A, ua), (B, ub) = lean(a, reach[0]), lean(b, reach[1])
    k = (v - (A + B) / 8) * 4 / 3; s = (B - A) * widen
    far = [A + ua * 260, B + ub * 260]
    line = lambda p, q: (p, p + (q - p) / 3, p + (q - p) * 2 / 3, q)
    return signed_distance(P, [(A, k - s, k + s, B), line(B, far[1]), line(far[1], far[0]), line(far[0], A)])


# each ray cools in its own way: colour from heart to tip, one row per tip
COOLING = (0, .15, .30, .45, .60, .70, .80, .88, .96)
RAYS = ["fffbdc fef9cf fdf19a fdd860 fcc468 f8b878 f2b48c ecb69c e4b8b2", "fffbdc fef5b8 fdd860 fdb755 fe9a4c fd8c50 fa8458 f58a64 f29a7c",
        "fffbdc fef0a0 fea020 f86410 f0681e f08c48 f2b080 f0c2a0 eeccba", "fffbdc fef0ad feb844 fc761e fc6230 f77848 f29262 efac86 eebca4",
        "fffbdc fef8cb fff3a8 fed870 fed694 fcd29c facca4 f6c8b0 f0c8c0", "fffbdc fefbdf fdf7bf fee07a fed68e fccc98 f8c2a2 f2beb0 eabec4",
        "fffbdc fdfbdd fef6c2 feea92 fed898 fcd3a6 fcd6b6 fbdcc6 fae2d6"]


def blur(img, n, passes=3):
    """Box blur of a SIZE x SIZE picture given as a flat pixel list."""
    a = img.reshape(SIZE, SIZE, -1); h = n // 2
    for axis in (0, 1) * passes:
        pad = [(0, 0)] * 3; pad[axis] = (h + 1, h)
        c = np.cumsum(np.pad(a, pad, "edge"), axis)
        a = (np.take(c, range(n, n + SIZE), axis) - np.take(c, range(SIZE), axis)) / n
    return a.reshape(len(img), -1)


def burst(P, sd):
    """The burst as cooling glass: hot in the middle, folded into petals, cold at the tips."""
    r = np.hypot(P[:, 0] - C[0], P[:, 1] - C[1])
    ang = np.arctan2(P[:, 1] - C[1], P[:, 0] - C[0])
    rays = np.array([math.atan2(y - C[1], x - C[0]) for x, y in TIPS])
    size = np.array([math.hypot(x - C[0], y - C[1]) for x, y in TIPS])
    k = np.exp((np.cos(ang[:, None] - rays) - 1) * 14); k /= k.sum(1, keepdims=True)
    cold = r / (k @ size)                                                # 0 at the heart, 1 at the tip
    sheets = [petal_sd(P, *p) for p in PETALS]

    # the light running along each ray
    ray = sum(k[:, i, None] * ramp(cold, list(zip(COOLING, row.split()))) for i, row in enumerate(RAYS))
    col = ray

    for (valley, *_, edge_soft), d in zip(PETALS, sheets):
        gold = valley in (5, 6); inn = np.clip(-d, 0, None)
        apex = step(215, 90, r) * (.62 if valley == 2 else 1)                                          # thin glass over the heart glows through
        # one edge of a sheet is the fold, the other dissolves into the light beside it
        side = k[:, (valley + 1) % 7] / (k[:, valley] + k[:, (valley + 1) % 7] + 1e-9)
        soft = edge_soft[0] + (edge_soft[1] - edge_soft[0]) * side
        # the sheet shades what lies under it; that contrast is the fold, no outline is drawn
        cast = col * rgb("fdf4e8" if gold else "f8dcc0")
        col = mix(col, cast, .6 * step(110, 230, r) * np.exp(-np.clip(d, 0, None) / 16) * (d > -5) * np.clip(1.3 - soft / 14, 0, 1))
        inn = inn * {0: .74, 3: .80, 4: .66, 1: 1.05, 2: 1.0}.get(valley, 1)
        if gold:
            face = ramp(inn, [(0, "ffe48a"), (26, "ffd77c"), (70, "fdc890"), (130, "f8c0ac")])
        else:
            face = mix(ramp(inn, [(0, "ff9428"), (12, "ff7a12"), (40, "fb5a04"), (85, "f04400"), (160, "e23408")]),
                       ramp(inn, [(0, "ffec86"), (12, "ffdc56"), (28, "ffc030"), (50, "ff9c14"), (80, "fd7606"), (118, "f45200"), (165, "ea3e00")]), apex)
        if valley == 3:
            face = mix(face, rgb("ff5a58"), .50 * np.exp(-((P[:, 0]-492)**2 + (P[:, 1]-815)**2) / 2600))
        # a sheen where the sheet curves away from the fold
        if not gold:
            face = mix(face, rgb("ff9a48"), .20 * np.exp(-((inn - 15) / 9) ** 2) * step(150, 260, r))
        # towards the tips the sheet cools into the ray, a shade deeper, so its fold runs all the way out
        face = mix(face, ray * rgb("fff0ea" if gold else "f6c6b0"), step(.50, .96, cold))
        soft = soft * step(1.05, .55, cold) + 1.0 + (22 if gold else 2 if valley == 2 else 8) * step(200, 85, r)
        col = mix(col, face, step(soft, -soft, d) * (.62 * step(330, 190, r) if gold else 1))

    # the cold only reaches the skin of the glass, and only out at the tips
    col = mix(col, rgb("aeb0f6"), .60 * np.exp(np.clip(sd, None, 0) / 12) * step(.50, 1.0, cold))
    # focus: the heart is a glow without outline, the folds sharpen on their way out
    near, wide = blur(col, 9), blur(col, 27)
    col = mix(mix(col, near, .7 * step(270, 150, r)), wide, .9 * step(185, 85, r))
    alpha = .86 + .14 * step(1.0, .70, cold)
    return col, alpha * step(.7, -.7, sd)


def star_rim(P, sd):
    """The burst's own edge: light that swells, thins out and vanishes along the outline."""
    g = np.gradient(sd.reshape(SIZE, SIZE)); n = np.stack([g[1], g[0]], -1).reshape(-1, 2)
    n /= np.maximum(np.hypot(*n.T), 1e-6)[:, None]
    tip = np.min([np.hypot(P[:, 0] - x, P[:, 1] - y) for x, y in TIPS], 0)
    key = n @ np.array([-.50, -.866]); fill = n @ np.array([.34, .94])
    at_tip = np.exp(-(tip / 95) ** 2)
    white = np.clip(.95 * step(-.05, .95, key) + .80 * at_tip * step(-1.3, .3, key), 0, 1)
    gold = np.clip(.85 * step(.45, 1, fill) + .35 * at_tip, 0, 1)
    lit = np.clip(np.maximum(white, gold) + .20, 0, 1)
    tone = mix(np.broadcast_to(rgb("ffb45a"), (len(P), 3)), rgb("fff8f2"), white / (white + gold + .15))
    tone = mix(tone, rgb("e6e6ff"), .60 * at_tip)                                  # cold glass, cold light
    w = .8 + 1.5 * lit
    a = lit * np.exp(-((sd + w) / w) ** 2)                                         # the lip, of varying width
    inside = step(.7, -.7, sd)
    a = np.maximum(a, .34 * lit * np.exp(sd / 13) * inside)                        # light pooling behind it
    a = np.maximum(a, .30 * white * np.exp(-((sd + 11) / 2.6) ** 2) * inside)      # the far lip: thickness
    a = np.maximum(a, .30 * lit * np.exp(-sd / 7) * (1 - inside))                  # bloom on the glass around
    return tone, a


# ---------------------------------------------------------------- glass edge
BAND = 34.0          # thickness of the glass wall, in canvas px
WATCH = 1.0625       # the watchOS circle spans 1088 pt; its layers are drawn at 1024 and scaled


def wall(shape):
    """Depth from the tile's edge and outward normal, per canvas pixel."""
    c = np.arange(SIZE) + .5 - SIZE / 2; X, Y = np.meshgrid(c, c)
    # measured on ictool output: the square mask is a 328 px corner of exponent 2.6
    rad, e = (328.0, 2.6) if shape == "square" else (SIZE / 2, 2.0)
    qx, qy = (np.clip(abs(v) - (SIZE / 2 - rad), 1e-6, None) for v in (X, Y))
    rho = (qx ** e + qy ** e) ** (1 / e)
    nx, ny = (qx / rho) ** (e - 1), (qy / rho) ** (e - 1); g = np.hypot(nx, ny)
    return ((rad - rho) / g).ravel(), np.stack([np.sign(X) * nx / g, np.sign(Y) * ny / g], -1).reshape(-1, 2)


def edge(shape, scene):
    """Returns (refraction colour, alpha), (highlight colour, alpha) for the glass wall."""
    depth, normal = wall(shape); zoom = 1 if shape == "square" else WATCH
    c = np.arange(SIZE) + .5
    Q = np.stack(np.meshgrid(c, c), -1).reshape(-1, 2)
    Q = ((Q - SIZE / 2) * zoom + SIZE / 2) / K + (OX, OY)
    near = depth < 190; depth, normal, Q = depth[near], normal[near], Q[near]

    # refraction: the wall bends sight inward, steeply at the rim; each channel bends differently
    u = np.clip(1 - depth / BAND, 0, 1)
    bend = 24 + 185 * u ** 1.5
    bent = np.stack([scene(Q - normal * (bend * k)[:, None])[:, i] for i, k in enumerate((1.05, 1.0, .95))], -1)
    grey = (bent @ [.3, .59, .11])[:, None]
    bent = np.clip(grey + (bent - grey) * 1.3, 0, 1) ** 1.15
    bent = mix(bent, 1 - (1 - bent) * .5, .32 * np.exp(-((depth - BAND * .42) / 9) ** 2))   # the wall is lit from within
    bent = mix(bent, bent ** 1.3 * .92, .8 * np.exp(-((depth - BAND * .84) / 5) ** 2))        # the wall's far side, in shade

    # caustics: every ray of the burst lands on the wall, and lights it there
    ang = np.arctan2(Q[:, 1] - C[1], Q[:, 0] - C[0])
    lobe = lambda a, w, d=0: np.exp((np.cos(ang - a - d) - 1) / w ** 2)
    rays = [math.atan2(y - C[1], x - C[0]) for x, y in TIPS]
    power = (.75, .8, 1.0, .9, .85, .8, .6)
    burn = np.stack([sum(p * lobe(a, .10, d) for a, p in zip(rays, power)) for d in (.022, 0, -.022)], -1)
    sky = .9 * lobe(math.radians(-137), .20) + .5 * lobe(math.radians(-62), .16)
    ground = .85 * lobe(math.radians(43), .20)
    hot = np.clip(burn.max(1), 0, 1); fire = np.clip(burn * rgb("ffb640") * 1.25, 0, 1)
    fire = np.where(hot[:, None] > 1e-3, fire / np.maximum(fire.max(1, keepdims=True), 1e-3), 1)
    amb = np.clip(sky + ground, 0, 1)
    tone = mix(np.broadcast_to(rgb("fffaf4"), fire.shape), fire, hot / (hot + amb + .12))

    line = lambda at, w: np.exp(-((depth - at) / w) ** 2)
    lit = np.clip(hot + amb, 0, 1)
    # the wall is clear where no light reaches it, and dissolves into the tile instead of framing it
    cover = step(BAND + 1.6, BAND - 1.6, depth) * (.34 + .56 * lit + .30 * u * (1 - lit))
    core = line(BAND * .50, 1.5 + 5.5 * lit)
    a = lit * core                                                                 # streak inside the wall
    tone = mix(tone, rgb("fffdf6"), .9 * core ** 3 * step(.5, .95, lit))                # its heart burns white
    a = np.maximum(a, (.07 + .80 * lit ** 1.3) * line(BAND, 1.2 + 1.2 * lit))                         # inner lip
    a = np.maximum(a, (.34 + .60 * lit) * line(2.2, 1.5 + .9 * lit))                          # outer lip
    a = np.maximum(a, .55 * lit ** 1.4 * np.exp(-np.clip(depth - BAND, 0, None) / 40) * (depth > BAND))  # spill
    a = np.maximum(a, (.30 * amb + .72 * hot) * (depth <= BAND))

    def full(col, al):
        C4, A4 = np.ones((SIZE * SIZE, 3)), np.zeros(SIZE * SIZE); C4[near], A4[near] = col, al
        return C4, A4
    return full(bent, cover), full(tone, np.clip(a, 0, 1))


def spread(fn, P):
    """Runs a per-pixel function in tiles on all cores."""
    with ThreadPoolExecutor() as pool:
        return np.concatenate(list(pool.map(fn, np.array_split(P, 64))))


def night(c):
    grey = (c @ [.3, .59, .11])[:, None]
    return np.clip(grey + (c - grey) * 1.3, 0, 1) ** 1.6 * .46


def main():
    palette = json.loads((HERE / "palette.json").read_text())
    g = (np.arange(SIZE) + .5) / K
    P = np.stack(np.meshgrid(g + OX, g + OY), -1).reshape(-1, 2)
    doc = HERE / "ExplosiveSandbox.icon"; assets = doc / "Assets"; assets.mkdir(parents=True, exist_ok=True)
    sd = star_sd(P)

    bg = spread(lambda q: backdrop(q[:, :2], palette, q[:, 2]), np.column_stack([P, sd]))
    write_png(assets / "1-backdrop.png", bg)
    write_png(assets / "1-backdrop-dark.png", night(bg))

    col, alpha = burst(P, sd)
    write_png(assets / "3-burst.png", col, alpha)

    # what the wall refracts is out of focus
    soft = blur(bg, 23, 2)

    def scene(q):
        """Reads the finished backdrop at concept coordinates (bilinear), plus the burst's glow."""
        x, y = (np.clip((q[:, i] - o) * K - .5, 0, SIZE - 1.001) for i, o in enumerate((OX, OY)))
        ix, iy = x.astype(int), y.astype(int); fx, fy = (x - ix)[:, None], (y - iy)[:, None]
        at = lambda a, b: soft[b * SIZE + a]
        out = (at(ix, iy) * (1-fx) + at(ix+1, iy) * fx) * (1-fy) + (at(ix, iy+1) * (1-fx) + at(ix+1, iy+1) * fx) * fy
        warm = np.exp(-(np.hypot(q[:, 0] - C[0], q[:, 1] - C[1]) / 330) ** 4)
        return mix(out, rgb("ffa040"), .5 * warm)

    for shape, tag in (("square", ""), ("circle", "-watch")):
        (refr, ra), (glint, ga) = edge(shape, scene)
        write_png(assets / f"5-wall{tag}.png", refr, ra)
        write_png(assets / f"5-wall-dark{tag}.png", np.clip(night(refr) * 1.5, 0, 1), ra)
        write_png(assets / f"6-glint{tag}.png", glint, ga)

    d = svg_path(star(VALLEYS)); head = '<svg xmlns="http://www.w3.org/2000/svg" width="1024" height="1024" viewBox="0 0 1024 1024">'
    (assets / "2-glass.svg").write_text(f'{head}<path d="{d}" fill="#ffd9c4" fill-opacity=".10"/></svg>\n')
    write_png(assets / "4-rim.png", *star_rim(P, sd))

    only = lambda *on: [{"value": "light" not in on}] + [{"appearance": k, "value": k not in on} for k in ("dark", "tinted")]
    layer = lambda f, **kw: {"name": f.rsplit(".", 1)[0], "image-name": f, "glass": False, **kw}
    # the watchOS circle is wider than 1024, so a full-bleed image needs to grow to reach its edge
    place = lambda k: {"scale": k, "translation-in-points": [0, 0]}
    bleed = {"position-specializations": [{"value": place(1)}, {"idiom": "watchOS", "value": place(WATCH + .004)}]}
    off = {"shadow": {"kind": "none", "opacity": 0}, "specular": False, "translucency": {"enabled": False, "value": 0}}
    doc_json = {
        "fill": {"linear-gradient": ["srgb:0.62000,0.68000,0.84000,1.00000", "srgb:0.84000,0.42000,0.28000,1.00000"],
                 "orientation": {"start": {"x": .4, "y": 0}, "stop": {"x": .6, "y": .8}}},
        "groups": [
            *({"name": f"Glass edge{tag}", "hidden-specializations": [{"value": bool(tag)}, {"idiom": "watchOS", "value": not tag}],
               "layers": [
                   layer(f"6-glint{tag}.png", position=place(WATCH if tag else 1),
                         **{"opacity-specializations": [{"value": 1}, {"appearance": "dark", "value": .8}, {"appearance": "tinted", "value": .7}]}),
                   layer(f"5-wall{tag}.png", position=place(WATCH if tag else 1), **{"hidden-specializations": only("light")}),
                   layer(f"5-wall-dark{tag}.png", position=place(WATCH if tag else 1), **{"hidden-specializations": only("dark")})], **off}
              for tag in ("", "-watch")),
            {"name": "Burst", "layers": [layer("4-rim.png"), layer("3-burst.png")], **off},
            {"name": "Glass", "layers": [layer("2-glass.svg", glass=True)],
             "shadow": {"kind": "none", "opacity": 0}, "specular": False, "translucency": {"enabled": True, "value": .5}},
            {"name": "Backdrop", "layers": [
                layer("1-backdrop.png", **{"hidden-specializations": only("light")}, **bleed),
                layer("1-backdrop-dark.png", **{"hidden-specializations": only("dark")}, **bleed)], **off},
        ],
        "supported-platforms": {"circles": ["watchOS"], "squares": "shared"},
    }
    (doc / "icon.json").write_text(json.dumps(doc_json, indent=2) + "\n")
    print("wrote", doc)


if __name__ == "__main__":
    main()
