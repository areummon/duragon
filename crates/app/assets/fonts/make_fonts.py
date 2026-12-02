# nix-shell -p 'python3.withPackages (p: [p.fonttools p.brotli])' --run "python3 make_fonts.py <dir with the four *-latin-wght-*.woff2 files> static"
# Byte-identical output needs SOURCE_DATE_EPOCH, which nix-shell sets.
import sys, os
from fontTools.ttLib import TTFont
from fontTools.varLib import instancer

src, out = sys.argv[1:3]
os.makedirs(out, exist_ok=True)
LABELS = {400: "Regular", 420: "W420", 500: "Medium", 600: "SemiBold", 700: "Bold"}

jobs = {
    "instrument-sans": ("Instrument Sans", [400, 420, 500, 600, 700]),
    "newsreader": ("Newsreader", [400, 420, 500, 600, 700]),
}
for slug, (fam, weights) in jobs.items():
    for style in ("normal", "italic"):
        path = f"{src}/{slug}-latin-wght-{style}.woff2"
        for w in weights:
            f = TTFont(path)
            f.flavor = None
            inst = instancer.instantiateVariableFont(f, {"wght": w}, updateFontNames=False)
            name = inst["name"]
            italic = style == "italic"
            if w == 700:
                subfamily = "Bold Italic" if italic else "Bold"
            else:
                subfamily = "Italic" if italic else "Regular"
            for rec in list(name.names):
                if rec.nameID in (1, 16):
                    rec.string = fam
                elif rec.nameID in (2, 17):
                    rec.string = subfamily
            # Every face needs its own full name (4), unique id (3) and PostScript name (6): CoreText and DirectWrite
            # identify faces by them and would collapse weights that share one.
            label = LABELS[w]
            ps_style = "Italic" if italic and label == "Regular" else label + ("Italic" if italic else "")
            ps = fam.replace(" ", "") + "-" + ps_style
            for nid, text in ((4, f"{fam} {label}" + (" Italic" if italic else "")), (3, f"{ps};static"), (6, ps)):
                name.removeNames(nameID=nid)
                name.setName(text, nid, 3, 1, 0x409)
                name.setName(text, nid, 1, 0, 0)
            inst["OS/2"].usWeightClass = w
            if w == 700:
                inst["OS/2"].fsSelection = (inst["OS/2"].fsSelection & ~0x40) | 0x20
                inst["head"].macStyle |= 1
            if italic:
                inst["OS/2"].fsSelection = (inst["OS/2"].fsSelection & ~0x40) | 0x01
                inst["head"].macStyle |= 2
            o = f"{out}/{slug}-{w}-{style}.ttf"
            inst.save(o)
            print(o, os.path.getsize(o))
