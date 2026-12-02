#!/usr/bin/env python3
"""Draw the FlatCraft icon sources: the F peel.

usage: python3 assets/branding/icon/draw.py

Writes every SVG source in this folder (app*.svg, document*.svg). Edit this script, not the
SVG files, then run it and export.py. See assets/branding/README.md.

The picture: the material is a floor that runs back to the horizon. A big block letter F was
cut out of it and stands up almost straight; its foot still lies on the floor and curls up
into the letter. The hole it left is drawn like a slanted drop shadow, leaning back and to the
right from the foot, outlined by the magenta cut line.

The big drawings come from a small perspective camera. The small drawings (16 to 64 px) are
made of whole pixels: the same F, upright and flat, and a hole with 45 degree stairs.
"""
import math
import os

from squircle import squircle

HERE = os.path.dirname(os.path.abspath(__file__))

PALETTE = """  <style>
    /* FlatCraft palette. Every icon source carries the same block; export.py checks that they agree. */
    svg {
      --mat: #0E3533;          /* mat teal (social image) */
      --mat-deep: #0A2120;     /* deep mat: the background of the social image */
      --mat-line: #7FE0D2;     /* the mat's printed grid (social image) */
      --teal: #2BB3A3;         /* second brand colour ("Craft" on the social image) */
      --cut: #FF3D8B;          /* neon magenta: the cut line and the cut edge of the F */
      --cut-ink: #B0145A;      /* magenta for thin lines on light grounds (not used by the icon yet) */
      --paper: #F3ECDD;        /* warm paper (text on the social image) */
      --card: #FFFFFF;         /* the F, the document page, the hole of the dark icon */
      --ink: #0A0F14;          /* deep slate ink (the app's dark bg): the hole, the document's outline */
      --floor-far: #3A414A;    /* the floor at the horizon: dark, so the white F stands out */
      --floor-dusk: #6A727C;   /* the floor a quarter down; also the flat floor of the small drawings */
      --floor-haze: #9BA1AA;   /* the middle of the floor */
      --floor-near: #BEC3CA;   /* the near floor, the background of the touch icon */
      --floor-grid: #5A616B;   /* the grid on the floor, like a cutting mat */
      --back-fold: #AEB4BC;    /* the edge of the plate and of the F, the F on the page where it bends */
      --floor-mid: #CBD0D6;    /* the F on the page just above the bend */
      --back-mid: #DADEE4;     /* the F on the page at its foot */
      --floor-flat: #B9BFC6;   /* the F on the page at the top, the F of the small document drawings */
      --face-dip: #C7CCD3;     /* the F where it bends up from the floor */
      --face-low: #E9EDF2;     /* the F just above the bend */
      --back-tip: #F3F7FB;     /* the top of the F, the page's folded corner */
      --dark-far: #171D25;     /* the dark icon: the far floor and the plate edge */
      --dark-mid: #20262E;     /* the dark icon: the middle of the floor */
      --dark-near: #282F37;    /* the dark icon: the near floor */
      --dark-f-fold: #79818B;  /* the dark icon's F: the bend and its edge */
      --dark-f-mid: #B0B6BE;   /* the dark icon's F: foot and lower part */
      --dark-f-tip: #DADFE4;   /* the dark icon's F: the top */
    }
  </style>
"""


def head(size, title, desc):
    return (f'<svg xmlns="http://www.w3.org/2000/svg" width="{size}" height="{size}" '
            f'viewBox="0 0 {size} {size}" role="img" aria-labelledby="t d">\n'
            f'  <title id="t">{title}</title>\n  <desc id="d">{desc}</desc>\n' + PALETTE)


def num(v):
    return f'{v:.2f}'.rstrip('0').rstrip('.')


def path(pts):
    return 'M' + ' L'.join(f'{x:.1f} {y:.1f}' for x, y in pts) + 'Z'


# ---------------------------------------------------------------- the big drawing (1024 grid)

class Cam:
    """A pinhole camera above the floor (z up), looking along +y, turned by yaw."""

    def __init__(self, height, dist, pitch_deg, focal, cx, cy, yaw_deg):
        self.yaw = math.radians(yaw_deg)
        self.p = (0.0, -dist, height)
        a = math.radians(pitch_deg)
        self.f = (0, math.cos(a), -math.sin(a))
        self.u = (0, math.sin(a), math.cos(a))
        self.focal, self.cx, self.cy = focal, cx, cy

    def __call__(self, q):
        c, s = math.cos(self.yaw), math.sin(self.yaw)
        q = (q[0] * c - q[1] * s, q[0] * s + q[1] * c, q[2])
        d = (q[0] - self.p[0], q[1] - self.p[1], q[2] - self.p[2])
        x = d[0]
        y = d[1] * self.u[1] + d[2] * self.u[2]
        z = d[1] * self.f[1] + d[2] * self.f[2]
        return (self.cx + self.focal * x / z, self.cy - self.focal * y / z)


def letter_f(stem=0.30, top=0.70, bar=0.22, mid_v=0.50, mid=0.60, midh=0.20):
    """A block F in its own plane: u across, v up from the foot (0) to the top (1)."""
    return [(0, 0), (stem, 0), (stem, mid_v), (mid, mid_v), (mid, mid_v + midh), (stem, mid_v + midh),
            (stem, 1 - bar), (top, 1 - bar), (top, 1), (0, 1)]


# The approved camera and pose. theta: how far the F stands up (90 is straight up).
CAMERA = dict(height=1.2, dist=3.6, pitch_deg=10, focal=3000, cx=516, cy=395, yaw_deg=-5)
THETA, RADIUS, FLAT, HINGE, THICK = 82, 0.16, 0.05, -0.15, 0.04
SHADOW = (0.55, 0.6)   # the hole: shear back to the right, and squash, per unit of height
# The floor grid is laid out in the plane of the F and drawn the way the hole is, so the hole's
# edges run along its lines: as if the F was cut along the mat's grid. 0.1 apart; every edge of
# the F falls on a line except the bottom of the top bar (0.78).
GRID_STEP = 0.1
GRID_U, GRID_V = (-60, 60), (-15, 50)   # the lines, in steps from the F's left side and its foot


def geometry():
    """The outlines on the 1024 grid: front of the F, its back (the cut edge), the hole,
    and the line of the face gradient with the offsets of its stops."""
    cam = Cam(**CAMERA)
    th = math.radians(THETA)
    arc = RADIUS * th

    def bend(u, s, off=0.0):
        # s: distance along the F from its foot; off: towards its back side.
        if s <= FLAT:
            y, z, a = HINGE + s, 0.0, 0.0
        elif s <= FLAT + arc:
            a = (s - FLAT) / RADIUS
            y, z = HINGE + FLAT + RADIUS * math.sin(a), RADIUS * (1 - math.cos(a))
        else:
            a = th
            y = HINGE + FLAT + RADIUS * math.sin(th) + (s - FLAT - arc) * math.cos(th)
            z = RADIUS * (1 - math.cos(th)) + (s - FLAT - arc) * math.sin(th)
        return (u, y + off * math.sin(a), z - off * math.cos(a)), a

    base = letter_f()
    x_off = -(min(u for u, _ in base) + max(u for u, _ in base)) / 2
    f = [(u + x_off, v) for u, v in base]

    def outline(off):
        pts = []
        for i in range(len(f)):
            (u0, v0), (u1, v1) = f[i], f[(i + 1) % len(f)]
            steps = max(1, int(abs(v1 - v0) / 0.01))
            for k in range(steps):
                t = k / steps
                u, v = u0 + t * (u1 - u0), v0 + t * (v1 - v0)
                a = bend(u, v)[1]
                pts.append(cam(bend(u, v, off * min(1.0, a / 0.6))[0]))
        return pts

    front, back = outline(0.0), outline(THICK)
    k, c = SHADOW
    foot = max(y for _, y in front)

    def drop(p):
        # The hole: the front of the F, leaned back to the right and squashed like a shadow.
        x, y = p
        return x + k * (foot - y), foot - c * (foot - y)

    hole = [drop(p) for p in front]
    # The grid: lines of the F's plane, through the same bend, camera and shadow as the hole.
    # Lines across are straight; lines up follow the bend, so they get points along it.
    left = min(u for u, _ in f)
    curve = [FLAT + arc * i / 16 for i in range(17)]
    grid = []
    for i in range(GRID_V[0], GRID_V[1] + 1):
        v = i * GRID_STEP
        grid.append([drop(cam(bend(left + j * GRID_STEP, v)[0])) for j in GRID_U])
    for j in range(GRID_U[0], GRID_U[1] + 1):
        u = left + j * GRID_STEP
        grid.append([drop(cam(bend(u, v)[0])) for v in [GRID_V[0] * GRID_STEP, 0.0] + curve + [GRID_V[1] * GRID_STEP]])
    p_flat = cam(bend(x_off, FLAT)[0])
    p_mid = cam(bend(x_off, FLAT + arc / 2)[0])
    p_up = cam(bend(x_off, FLAT + arc)[0])
    p_top = cam(bend(x_off, 1.0)[0])
    tot = math.dist(p_flat, p_top)
    stops = [0.0] + [max(0.0, min(1.0, math.dist(p_flat, p) / tot)) for p in (p_mid, p_up)] + [1.0]
    grid_d = ''.join('M' + 'L'.join(f'{x:.1f} {y:.1f}' for x, y in line) for line in grid)
    return dict(front=front, back=back, hole=hole, grid=grid_d, line=(p_flat, p_top), stops=stops)


# The light floor gets dark fast towards the horizon, so the white F stands out; a grid like a
# cutting mat lies on it.
LIGHT = dict(floor=((0, 'floor-far'), (0.25, 'floor-dusk'), (0.5, 'floor-haze'), (1, 'floor-near')),
             grid='floor-grid', hole='ink',
             face=('card', 'face-dip', 'face-low', 'back-tip'), edge='back-fold', plate_edge='back-fold')
# On the white page the F takes a light slate grey, so it does not vanish into the page.
PAGE_LOOK = dict(LIGHT, grid=None, face=('back-mid', 'back-fold', 'floor-mid', 'floor-flat'))
DARK = dict(floor=((0, 'dark-far'), (0.35, 'dark-mid'), (1, 'dark-near')), grid=None, hole='card',
            face=('dark-f-mid', 'dark-f-fold', 'dark-f-mid', 'dark-f-tip'), edge='dark-f-fold', plate_edge='dark-far')
CUT_W = 14       # the cut line around the hole
EDGE_W = 3       # the edge of the F
GRID_W = 3       # the floor grid, see geometry()
GRID_FADE = ((0, 0), (0.3, 0.35), (1, 0.9))   # its opacity from the top of the plate to the bottom


def scene(g, look, floor=True, edge_w=EDGE_W):
    """defs and body of the big drawing on the 1024 grid."""
    (x1, y1), (x2, y2) = g['line']
    stops = ''.join(f'<stop offset="{num(o) if o not in (0.0, 1.0) else int(o)}" style="stop-color:var(--{c})"/>'
                    for o, c in zip(g['stops'], look['face']))
    defs = (f'    <linearGradient id="face" gradientUnits="userSpaceOnUse" x1="{x1:.1f}" y1="{y1:.1f}" '
            f'x2="{x2:.1f}" y2="{y2:.1f}">{stops}</linearGradient>\n')
    body = ''
    if floor:
        stops = ''.join(f'<stop offset="{num(o)}" style="stop-color:var(--{c})"/>' for o, c in look['floor'])
        defs += ('    <linearGradient id="floor" gradientUnits="userSpaceOnUse" x1="0" y1="0" x2="0" y2="1024">'
                 f'{stops}</linearGradient>\n')
        body += '      <rect id="floor" width="1024" height="1024" fill="url(#floor)"/>\n'
        if look.get('grid'):
            # Under the hole and the F, so they stay clean; it fades out towards the horizon.
            fade = ''.join(f'<stop offset="{num(o)}" style="stop-color:var(--{look["grid"]})" stop-opacity="{num(a)}"/>'
                           for o, a in GRID_FADE)
            defs += ('    <linearGradient id="grid-fade" gradientUnits="userSpaceOnUse" x1="0" y1="0" x2="0" y2="1024">'
                     f'{fade}</linearGradient>\n')
            body += (f'      <path id="grid" d="{g["grid"]}" style="fill:none;stroke:url(#grid-fade)" '
                     f'stroke-width="{GRID_W}"/>\n')
    hole = path(g['hole'])
    body += (f'      <path id="hole" d="{hole}" style="fill:var(--{look["hole"]})"/>\n'
             f'      <path id="cut-line" d="{hole}" style="fill:none;stroke:var(--cut)" stroke-width="{CUT_W}" stroke-linejoin="round"/>\n'
             f'      <path id="cut-edge" d="{path(g["back"])}" style="fill:var(--cut);stroke:var(--cut)" stroke-width="2" stroke-linejoin="round"/>\n'
             f'      <path id="letter" d="{path(g["front"])}" fill="url(#face)" style="stroke:var(--{look["edge"]})" stroke-width="{edge_w}" stroke-linejoin="round"/>\n')
    return defs, body


def around(k, cx=512, cy=512):
    return f'translate({num(cx)} {num(cy)}) scale({k:.6f}) translate(-512 -512)'


APP_DESC = ('A big block letter F stands up from a floor that runs back to the horizon. It was cut out of '
            'the floor and its foot still curls up from it. The hole it left leans back to the right like '
            'a shadow, outlined by the magenta cut line.')
DOC_DESC = ('A white page with a folded corner. On it the FlatCraft mark: a light slate block letter F stands up '
            'from the page, and the hole it left leans back to the right, outlined by the magenta cut line.')

PLATE = squircle(30, 30, 964)


def write(name, text):
    open(os.path.join(HERE, name), 'w', encoding='utf-8').write(text)


def app_master(g, name, look, title, desc):
    defs, body = scene(g, look)
    write(name, head(1024, title, desc) + '  <defs>\n' + defs +
          f'    <clipPath id="plate-clip"><path d="{PLATE}"/></clipPath>\n  </defs>\n'
          '  <g clip-path="url(#plate-clip)">\n' + body + '  </g>\n'
          f'  <path id="plate-edge" d="{PLATE}" style="fill:none;stroke:var(--{look["plate_edge"]})" stroke-width="6"/>\n'
          '</svg>\n')


def app_macos(g):
    # Apple's grid: the same drawing scaled onto an 824 plate with a 100 inset, and a plate shadow.
    defs, body = scene(g, LIGHT)
    plate = squircle(100, 100, 824)
    k = 824 / 964
    write('app-macos.svg', head(1024, 'FlatCraft app icon (macOS)', APP_DESC) + '  <defs>\n' + defs +
          f'    <clipPath id="plate-clip"><path d="{PLATE}"/></clipPath>\n'
          '    <filter id="plate-shadow" x="-0.1" y="-0.1" width="1.2" height="1.3">\n'
          '      <feDropShadow dx="0" dy="10" stdDeviation="5" flood-color="#000000" flood-opacity="0.3"/>\n'
          '    </filter>\n  </defs>\n'
          f'  <path id="plate-shadow" d="{plate}" style="fill:var(--back-fold)" filter="url(#plate-shadow)"/>\n'
          f'  <g transform="{around(k)}">\n'
          '    <g clip-path="url(#plate-clip)">\n' + body + '    </g>\n'
          f'    <path id="plate-edge" d="{PLATE}" style="fill:none;stroke:var(--back-fold)" stroke-width="6"/>\n'
          '  </g>\n</svg>\n')


def app_touch(g):
    # Full bleed for iOS, which adds its own mask: the drawing scaled until the plate fills the square.
    defs, body = scene(g, LIGHT)
    write('app-touch.svg', head(1024, 'FlatCraft touch icon', APP_DESC) + '  <defs>\n' + defs + '  </defs>\n'
          '  <rect width="1024" height="1024" style="fill:var(--floor-near)"/>\n'
          f'  <g transform="{around(1024 / 964)}">\n' + body + '  </g>\n</svg>\n')


PAGE = 'M228 96H656L832 272V892Q832 928 796 928H228Q192 928 192 892V132Q192 96 228 96Z'
DOC_SCALE, DOC_CX, DOC_CY = 0.6, 470, 560   # the mark on the page, left of and below the folded corner


def document(g):
    defs, body = scene(g, PAGE_LOOK, floor=False, edge_w=6)
    write('document.svg', head(1024, 'FlatCraft document icon', DOC_DESC) + '  <defs>\n' + defs +
          f'    <clipPath id="page-clip"><path d="{PAGE}"/></clipPath>\n'
          '    <filter id="contact" x="-0.1" y="-0.1" width="1.2" height="1.2" color-interpolation-filters="sRGB">\n'
          '      <feGaussianBlur in="SourceAlpha" stdDeviation="4"/>\n'
          '      <feOffset dy="4.8" result="b"/>\n'
          '      <feFlood style="flood-color:var(--ink)" flood-opacity="0.5"/>\n'
          '      <feComposite in2="b" operator="in"/>\n'
          '      <feMerge><feMergeNode/><feMergeNode in="SourceGraphic"/></feMerge>\n'
          '    </filter>\n  </defs>\n'
          f'  <path id="page" d="{PAGE}" style="fill:var(--card)" filter="url(#contact)"/>\n'
          '  <g clip-path="url(#page-clip)">\n'
          f'    <g transform="{around(DOC_SCALE, DOC_CX, DOC_CY)}">\n' + body + '    </g>\n  </g>\n'
          f'  <path id="page-edge" d="{PAGE}" style="fill:none;stroke:var(--ink)" stroke-opacity="0.7" stroke-width="12" stroke-linejoin="round"/>\n'
          '  <path id="fold" d="M656 96V272H832Z" style="fill:var(--back-tip);stroke:var(--ink)" stroke-opacity="0.7" stroke-width="12" stroke-linejoin="round"/>\n'
          '</svg>\n')


# ---------------------------------------------------------------- the small drawings (whole pixels)

# The F of the big drawing, made upright and flat, on the 1024 grid of app.svg (plate 30 to 994):
# stem from x 248 to 484, top 148, foot 878; top bar to x 806 down to 325; middle arm to x 722
# from 388 to 548. The curled foot reaches out to x 220.
F_BOX = dict(left=248, stem=484, top=148, foot=878, bar=325, top_right=806, mid_top=388, mid_bottom=548,
             mid_right=722, foot_left=220)
SQUASH = 0.6   # the hole is the F squashed to 0.6 of its height and leaned back at 45 degrees


def cells_of(px):
    """The cells (column, row) of the F, its cut edge, the hole and the cut line, from px(v), which
    maps a 1024 coordinate of app.svg to a pixel edge. Every edge of the F is a whole pixel."""
    b = {k: round(px(v)) for k, v in F_BOX.items()}
    b['bar'] = max(b['bar'], b['top'] + 1)
    b['mid_top'] = max(b['mid_top'], b['bar'] + 1)
    b['mid_bottom'] = max(b['mid_bottom'], b['mid_top'] + 1)
    foot = b['foot']
    rects = [(b['left'], b['stem'], b['top'], foot),
             (b['left'], b['top_right'], b['top'], b['bar']),
             (b['left'], b['mid_right'], b['mid_top'], b['mid_bottom'])]
    letter = {(i, j) for x0, x1, y0, y1 in rects for i in range(x0, x1) for j in range(y0, y1)}
    letter |= {(i, foot - 1) for i in range(b['foot_left'], b['left'])}

    def row(y):
        return foot - round(SQUASH * (foot - y))

    hole = set()
    for x0, x1, y0, y1 in rects:
        for j in range(row(y0), row(y1)):
            lean = foot - 1 - j
            hole |= {(i + lean, j) for i in range(x0, x1)}
    return b, letter, hole


def outline_cells(hole):
    """The cells around the hole that touch it on a side: the cut line, as whole pixel stairs."""
    return {(i + di, j + dj) for i, j in hole for di, dj in ((1, 0), (-1, 0), (0, 1), (0, -1))} - hole


def runs(cells):
    out = []
    for j in sorted({j for _, j in cells}):
        xs = sorted(i for i, jj in cells if jj == j)
        start = prev = xs[0]
        for i in xs[1:] + [None]:
            if i is not None and i == prev + 1:
                prev = i
                continue
            out.append(f'M{start} {j}h{prev - start + 1}v1h-{prev - start + 1}z')
            if i is not None:
                start = prev = i
    return ''.join(out)


def mark_cells(px, rim, face):
    """The layers of the small mark as (id, colour, cells), bottom first."""
    b, letter, hole = cells_of(px)
    # The cut line also runs on under the curled foot.
    cut = outline_cells(hole) | {(i, b['foot']) for i in range(b['foot_left'], b['left'])}
    edge = set()
    if rim:
        # The back of the F shows as a thin magenta edge right of the stem, in the gap under the
        # top bar and below the middle arm.
        edge = {(b['stem'], j) for j in list(range(b['bar'], b['mid_top'])) + list(range(b['mid_bottom'], b['foot']))}
    layers = [('hole', 'ink', hole - letter), ('cut-line', 'cut', (cut | edge) - letter), ('letter', face, letter)]
    return [(n, c, s) for n, c, s in layers if s]


def cells_svg(layers, clip):
    out = f'  <g clip-path="url(#{clip})" shape-rendering="crispEdges">\n'
    for n, c, s in layers:
        out += f'    <path id="{n}" d="{runs(s)}" style="fill:var(--{c})"/>\n'
    return out + '  </g>\n'


# Small app drawings: size, plate origin and plate size in pixels. The macOS ones sit on Apple's grid.
APP_SMALL = {'app-16.svg': (16, 0, 16), 'app-24.svg': (24, 1, 22), 'app-32.svg': (32, 1, 30),
             'app-48.svg': (48, 1, 46), 'app-64.svg': (64, 1, 62),
             'app-macos-16.svg': (16, 1, 14), 'app-macos-32.svg': (32, 3, 26), 'app-macos-64.svg': (64, 6, 52)}
# Small document drawings: size, page outline (left, top, fold, right, bottom on half pixels),
# stroke opacity of the page edge.
DOC_SMALL = {'document-16.svg': (16, (2.5, 0.5, 9.5, 13.5, 15.5, 4.5), 0.85),
             'document-24.svg': (24, (3.5, 0.5, 14.5, 20.5, 23.5, 6.5), 0.8),
             'document-32.svg': (32, (4.5, 1.5, 19.5, 27.5, 30.5, 9.5), 0.8),
             'document-48.svg': (48, (6.5, 2.5, 29.5, 41.5, 45.5, 14.5), 0.75)}


def small_drawings():
    for name, (n, p0, ps) in APP_SMALL.items():
        def px(v, p0=p0, ps=ps):
            return p0 + (v - 30) * ps / 964
        plate = squircle(p0, p0, ps, 96)
        edge = squircle(p0 + 0.5, p0 + 0.5, ps - 1, 96)
        mac = 'macos' in name
        title = f'FlatCraft app icon{" (macOS)" if mac else ""}, {n} px'
        desc = APP_DESC + f' Drawn for {n} px on whole pixels: flat colours and 45 degree stairs.'
        write(name, head(n, title, desc) + f'  <defs>\n    <clipPath id="plate-clip"><path d="{plate}"/></clipPath>\n  </defs>\n'
              f'  <path id="plate" d="{plate}" style="fill:var(--floor-dusk)"/>\n'
              + cells_svg(mark_cells(px, n >= 24, 'card'), 'plate-clip')
              + f'  <path id="plate-edge" d="{edge}" style="fill:none;stroke:var(--back-fold)" stroke-width="1"/>\n</svg>\n')
    for name, (n, (l, t, fx, r, btm, fy), op) in DOC_SMALL.items():
        def px(v, n=n):
            return n / 1024 * (DOC_CX + (v - 512) * DOC_SCALE)
        page = f'M{num(l)} {num(t)}H{num(fx)}L{num(r)} {num(fy)}V{num(btm)}H{num(l)}Z'
        fold = f'M{num(fx)} {num(t)}V{num(fy)}H{num(r)}Z'
        desc = DOC_DESC + f' Drawn for {n} px on whole pixels.'
        write(name, head(n, f'FlatCraft document icon, {n} px', desc) +
              f'  <defs>\n    <clipPath id="page-clip"><path d="{page}"/></clipPath>\n  </defs>\n'
              f'  <path id="page" d="{page}" style="fill:var(--card)"/>\n'
              + cells_svg(mark_cells(px, n >= 32, 'floor-flat'), 'page-clip')
              + f'  <path id="page-edge" d="{page}" style="fill:none;stroke:var(--ink)" stroke-opacity="{op}" stroke-width="1" stroke-linejoin="round"/>\n'
              f'  <path id="fold" d="{fold}" style="fill:var(--back-tip);stroke:var(--ink)" stroke-opacity="{op}" stroke-width="1" stroke-linejoin="round"/>\n</svg>\n')


def main():
    g = geometry()
    app_master(g, 'app.svg', LIGHT, 'FlatCraft app icon', APP_DESC)
    app_master(g, 'app-dark.svg', DARK, 'FlatCraft app icon, dark appearance',
               'The FlatCraft app icon in the dark: the floor is a deep slate, the F is a light slate and '
               'the hole shows the white backing, outlined by the magenta cut line.')
    app_macos(g)
    app_touch(g)
    document(g)
    small_drawings()


if __name__ == '__main__':
    main()
