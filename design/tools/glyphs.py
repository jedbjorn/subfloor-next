# Extracts the outlines the wordmark is drawn from, and applies the custom cuts.
# Output: tools/glyphs.json (font units, y up). Run: python3 tools/glyphs.py
import json, os
from fontTools.ttLib import TTFont
from fontTools.varLib.instancer import instantiateVariableFont
from fontTools.pens.svgPathPen import SVGPathPen
from fontTools.pens.boundsPen import BoundsPen

HERE = os.path.dirname(os.path.abspath(__file__))
FONTS = os.path.join(HERE, '..', 'assets', 'fonts')

def outline(font, name):
    pen = SVGPathPen(font.getGlyphSet(), lambda v: ('%.1f' % v).rstrip('0').rstrip('.'))
    font.getGlyphSet()[name].draw(pen)
    return pen.getCommands()

def bounds(font, name):
    pen = BoundsPen(font.getGlyphSet())
    font.getGlyphSet()[name].draw(pen)
    return [round(v, 1) for v in pen.bounds]

def instance(path, wght):
    return instantiateVariableFont(TTFont(path), {'wght': wght})

def cut_top_left(font, name, slope=0.5):
    """Cut the top of every vertical stem at the mark's 2:1 slope: the left corner drops by half the stem width."""
    glyf = font['glyf']
    g = glyf[name]
    coords, ends, flags = g.getCoordinates(glyf)
    pts = [list(p) for p in coords]
    n = len(pts)
    start = 0
    changed = 0
    for e in ends:
        idx = list(range(start, e + 1))
        m = len(idx)
        for k in range(m):
            a = idx[k]; b = idx[(k + 1) % m]
            # a flat top edge between two on-curve points, with verticals on both sides
            if flags[a] & 1 and flags[b] & 1 and abs(pts[a][1] - pts[b][1]) < 0.5 and pts[a][0] != pts[b][0]:
                pa = idx[(k - 1) % m]; nb = idx[(k + 2) % m]
                if abs(pts[pa][0] - pts[a][0]) < 0.5 and abs(pts[nb][0] - pts[b][0]) < 0.5 \
                   and pts[pa][1] < pts[a][1] and pts[nb][1] < pts[b][1]:
                    left = a if pts[a][0] < pts[b][0] else b
                    width = abs(pts[a][0] - pts[b][0])
                    pts[left][1] -= width * slope
                    changed += 1
        start = e + 1
    from fontTools.ttLib.tables._g_l_y_f import GlyphCoordinates
    g.coordinates = GlyphCoordinates([tuple(p) for p in pts])
    return changed

out = {}

# Wordmark: Inter at 660
f = instance(os.path.join(FONTS, 'inter.woff2'), 660)
cmap = f.getBestCmap()
word = {'upm': f['head'].unitsPerEm, 'xHeight': f['OS/2'].sxHeight, 'capHeight': f['OS/2'].sCapHeight, 'glyphs': {}}
for ch in 'Subflor':
    n = cmap[ord(ch)]
    word['glyphs'][ch] = {'d': outline(f, n), 'adv': f['hmtx'][n][0], 'box': bounds(f, n)}
for ch in 'blur':
    n = cmap[ord(ch)]
    c = cut_top_left(f, n)
    word['glyphs'][ch + '.cut'] = {'d': outline(f, n), 'adv': f['hmtx'][n][0], 'cuts': c, 'box': bounds(f, n)}
out['word'] = word

# "Next" as a word, lighter, for the alternative lockup; and the numeral
f2 = instance(os.path.join(FONTS, 'inter.woff2'), 360)
cmap2 = f2.getBestCmap()
nxt = {'upm': f2['head'].unitsPerEm, 'glyphs': {}}
for ch in 'Next2':
    n = cmap2[ord(ch)]
    nxt['glyphs'][ch] = {'d': outline(f2, n), 'adv': f2['hmtx'][n][0], 'box': bounds(f2, n)}
out['light'] = nxt

# Generation marker: JetBrains Mono 600 capitals
m = instance(os.path.join(FONTS, 'jetbrains-mono.woff2'), 600)
cm = m.getBestCmap()
mono = {'upm': m['head'].unitsPerEm, 'capHeight': m['OS/2'].sCapHeight, 'glyphs': {}}
for ch in 'NEXT2SUBFLOR':
    n = cm[ord(ch)]
    mono['glyphs'][ch] = {'d': outline(m, n), 'adv': m['hmtx'][n][0], 'box': bounds(m, n)}
out['mono'] = mono

# Generation marker at header sizes: heavier, so the stems hold at 6 px of cap height
mb = instance(os.path.join(FONTS, 'jetbrains-mono.woff2'), 740)
cmb = mb.getBestCmap()
monob = {'upm': mb['head'].unitsPerEm, 'capHeight': mb['OS/2'].sCapHeight, 'glyphs': {}}
for ch in 'NEXT':
    n = cmb[ord(ch)]
    monob['glyphs'][ch] = {'d': outline(mb, n), 'adv': mb['hmtx'][n][0], 'box': bounds(mb, n)}
out['monoBold'] = monob

json.dump(out, open(os.path.join(HERE, 'glyphs.json'), 'w'), indent=1)
print({k: list(v['glyphs'].keys()) for k, v in out.items()})
print({k: v.get('cuts') for k, v in word['glyphs'].items() if 'cuts' in v})
