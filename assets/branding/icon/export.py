#!/usr/bin/env python3
"""Export the FlatCraft app and document icons from the SVG sources in this folder.

Run from anywhere:  python3 assets/branding/icon/export.py
Needs: python3 with Pillow, rsvg-convert (librsvg), iconutil (macOS, for the .icns files)
and Google Chrome (for the social image). See assets/branding/README.md.

The sources keep their colours as CSS custom properties in one <style> block at the top.
rsvg-convert does not read var(), so every source is resolved to plain colours first.
"""
import os
import re
import shutil
import subprocess
import sys
import tempfile

from PIL import Image

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.abspath(os.path.join(HERE, '..', '..', '..'))
OUT = os.path.join(HERE, 'export')
APP_ID = 'io.github.jordiboehme.flatcraft'
DOC_ID = 'application-x-flatcraft'
CHROME = os.environ.get('CHROME', '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome')

# Which drawing makes which pixel size. From 128 px up the full drawing is used.
APP_SMALL = {16: 'app-16.svg', 24: 'app-24.svg', 32: 'app-32.svg', 48: 'app-48.svg', 64: 'app-64.svg'}
MAC_SMALL = {16: 'app-macos-16.svg', 32: 'app-macos-32.svg', 64: 'app-macos-64.svg'}
DOC_SMALL = {16: 'document-16.svg', 24: 'document-24.svg', 32: 'document-32.svg', 48: 'document-48.svg'}
HICOLOR = (16, 24, 32, 48, 64, 128, 256, 512)
ICO = (16, 24, 32, 48, 64, 256)
ICNS = ((16, 1), (16, 2), (32, 1), (32, 2), (128, 1), (128, 2), (256, 1), (256, 2), (512, 1), (512, 2))

VAR_DEF = re.compile(r'--([a-z][a-z-]*)\s*:\s*(#[0-9A-Fa-f]{6})')
VAR_USE = re.compile(r'var\(--([a-z][a-z-]*)\)')


def palette(text):
    return dict(VAR_DEF.findall(text))


def resolve(name):
    """The source with every var(--x) replaced by its colour."""
    text = open(os.path.join(HERE, name), encoding='utf-8').read()
    colours = palette(text)
    missing = sorted(set(VAR_USE.findall(text)) - set(colours))
    if missing:
        sys.exit(f'{name}: no colour for {", ".join(missing)}')
    return VAR_USE.sub(lambda m: colours[m.group(1)], text)


def check_palettes():
    sources = sorted(n for n in os.listdir(HERE) if n.endswith('.svg')) + [os.path.join('..', 'og-image.html')]
    first = None
    for n in sources:
        p = palette(open(os.path.join(HERE, n), encoding='utf-8').read())
        if first is None:
            first = (n, p)
        elif p != first[1]:
            sys.exit(f'{n}: the palette differs from {first[0]}. Keep the <style> blocks the same.')
    return first[1]


def render(name, size, tmp):
    src = os.path.join(tmp, name)
    if not os.path.exists(src):
        open(src, 'w', encoding='utf-8').write(resolve(name))
    png = os.path.join(tmp, f'{name}-{size}.png')
    subprocess.run(['rsvg-convert', '-w', str(size), '-h', str(size), src, '-o', png], check=True)
    return Image.open(png).convert('RGBA')


def pick(small, full, size):
    return small.get(size, full)


def write_png(im, path):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    im.save(path, optimize=True)


def icns(small, full, path, tmp):
    iconset = os.path.join(tmp, os.path.basename(path).replace('.icns', '.iconset'))
    os.makedirs(iconset, exist_ok=True)
    for size, scale in ICNS:
        px = size * scale
        suffix = '@2x' if scale == 2 else ''
        render(pick(small, full, px), px, tmp).save(os.path.join(iconset, f'icon_{size}x{size}{suffix}.png'))
    subprocess.run(['iconutil', '-c', 'icns', iconset, '-o', path], check=True)


def ico(small, full, path, tmp):
    frames = [render(pick(small, full, s), s, tmp) for s in ICO]
    big = frames[-1]
    big.save(path, format='ICO', sizes=[(s, s) for s in ICO], append_images=frames[:-1])


def hicolor(small, full, context, name, tmp):
    for s in HICOLOR:
        write_png(render(pick(small, full, s), s, tmp), os.path.join(OUT, 'hicolor', f'{s}x{s}', context, f'{name}.png'))
    svg = os.path.join(OUT, 'hicolor', 'scalable', context, f'{name}.svg')
    os.makedirs(os.path.dirname(svg), exist_ok=True)
    open(svg, 'w', encoding='utf-8').write(resolve(full))


def site(tmp):
    note = ('<!-- Made from assets/branding/icon/{src} by assets/branding/icon/export.py. '
            'Edit the source, not this file. -->\n')
    for src, dst in (('app-16.svg', 'site/favicon.svg'), ('app-32.svg', 'site/assets/img/mark.svg')):
        text = resolve(src).replace('\n', '\n' + note.format(src=src), 1)
        open(os.path.join(ROOT, dst), 'w', encoding='utf-8').write(text)
    render('app-touch.svg', 180, tmp).convert('RGB').save(os.path.join(ROOT, 'site/assets/img/apple-touch-icon.png'), optimize=True)


def og_image(tmp):
    if not os.path.exists(CHROME):
        print(f'skipped the social image: no Chrome at {CHROME} (set CHROME)')
        return
    shot = os.path.join(tmp, 'og.png')
    page = 'file://' + os.path.join(ROOT, 'assets', 'branding', 'og-image.html')
    subprocess.run([CHROME, '--headless', '--disable-gpu', '--hide-scrollbars', '--force-device-scale-factor=1',
                    '--window-size=1200,630', f'--screenshot={shot}', '--allow-file-access-from-files', page],
                   check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    im = Image.open(shot).convert('RGB')
    if im.size != (1200, 630):
        sys.exit(f'og-image: Chrome made {im.size}, not 1200x630')
    im.save(os.path.join(ROOT, 'site/assets/img/og-image.png'), optimize=True)


def legacy(tmp):
    # The app still loads these names (crates/flatcraft/src/main.rs). They hold the new icon
    # until the release work wires the files in export/ into the bundles.
    full = render('app-macos.svg', 1024, tmp)
    for n in ('icon-dark.png', 'icon-light.png'):
        write_png(full, os.path.join(ROOT, 'assets', 'branding', n))
    for n in ('icon-dark-256.png', 'icon-light-256.png'):
        write_png(render('app-macos.svg', 256, tmp), os.path.join(ROOT, 'assets', 'branding', n))


def main():
    check_palettes()
    if os.path.isdir(OUT):
        shutil.rmtree(OUT)
    os.makedirs(OUT)
    with tempfile.TemporaryDirectory() as tmp:
        icns(MAC_SMALL, 'app-macos.svg', os.path.join(OUT, f'{APP_ID}.icns'), tmp)
        icns(DOC_SMALL, 'document.svg', os.path.join(OUT, f'{DOC_ID}.icns'), tmp)
        ico(APP_SMALL, 'app.svg', os.path.join(OUT, f'{APP_ID}.ico'), tmp)
        ico(DOC_SMALL, 'document.svg', os.path.join(OUT, f'{DOC_ID}.ico'), tmp)
        hicolor(APP_SMALL, 'app.svg', 'apps', APP_ID, tmp)
        hicolor(DOC_SMALL, 'document.svg', 'mimetypes', DOC_ID, tmp)
        write_png(render('app-macos.svg', 1024, tmp), os.path.join(OUT, f'{APP_ID}-macos-1024.png'))
        write_png(render('app.svg', 1024, tmp), os.path.join(OUT, f'{APP_ID}-1024.png'))
        # The dark appearance (dark vinyl), for the Icon Composer icon of the release work.
        write_png(render('app-dark.svg', 1024, tmp), os.path.join(OUT, f'{APP_ID}-dark-1024.png'))
        legacy(tmp)
        site(tmp)
        if '--no-og' not in sys.argv:
            og_image(tmp)
    print(f'exported to {os.path.relpath(OUT, ROOT)}')


if __name__ == '__main__':
    main()
