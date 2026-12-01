#!/usr/bin/env python3
"""Print the SVG path of the icon plate: a superellipse |x|^5 + |y|^5 = 1, which has the
continuous curvature of Apple's icon shape (no circular corner arcs).

usage: python3 squircle.py X Y SIZE [STEPS]
  macOS master:       squircle.py 100 100 824      (Apple's grid: 824 plate, 100 px inset)
  Windows and Linux:  squircle.py 30 30 964        (edge to edge, about 94 %)
  small drawings:     squircle.py 0 0 16 96, squircle.py 1 1 30 96, ...
"""
import math
import sys


def squircle(x, y, size, steps=192, n=5.0):
    c = size / 2
    pts = []
    for i in range(steps):
        t = 2 * math.pi * i / steps
        cs, sn = math.cos(t), math.sin(t)
        px = x + c + c * math.copysign(abs(cs) ** (2 / n), cs)
        py = y + c + c * math.copysign(abs(sn) ** (2 / n), sn)
        pts.append(f'{px:.2f}'.rstrip('0').rstrip('.') + ' ' + f'{py:.2f}'.rstrip('0').rstrip('.'))
    return 'M' + ' '.join(pts) + 'Z'


if __name__ == '__main__':
    a = sys.argv[1:]
    if len(a) not in (3, 4):
        sys.exit(__doc__)
    print(squircle(float(a[0]), float(a[1]), float(a[2]), int(a[3]) if len(a) == 4 else 192))
