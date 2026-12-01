# nix-shell -p 'python3.withPackages (p: [p.fonttools p.brotli])' --run "python3 make_fonts.py <dir with the four *-latin-wght-*.woff2 files> static"
import sys, os
from fontTools.ttLib import TTFont
from fontTools.varLib import instancer

src, out = sys.argv[1:3]
os.makedirs(out, exist_ok=True)
jobs = {
    "instrument-sans": ("Instrument Sans", [400, 420, 500, 600]),
    "newsreader": ("Newsreader", [400, 420, 500, 600]),
}
for slug, (fam, weights) in jobs.items():
    for style in ("normal", "italic"):
        path = f"{src}/{slug}-latin-wght-{style}.woff2"
        for w in weights:
            f = TTFont(path)
            f.flavor = None
            inst = instancer.instantiateVariableFont(f, {"wght": w}, updateFontNames=False)
            name = inst["name"]
            for rec in list(name.names):
                if rec.nameID in (1, 16):
                    rec.string = fam
                elif rec.nameID in (2, 17):
                    rec.string = "Italic" if style == "italic" else "Regular"
            inst["OS/2"].usWeightClass = w
            if style == "italic":
                inst["OS/2"].fsSelection = (inst["OS/2"].fsSelection & ~0x40) | 0x01
                inst["head"].macStyle |= 2
            o = f"{out}/{slug}-{w}-{style}.ttf"
            inst.save(o)
            print(o, os.path.getsize(o))
