# nix-shell -p 'python3.withPackages (p: [p.fonttools p.brotli])' --run "python3 make_fonts.py <woff2 dir> static"
# Byte-identical output needs SOURCE_DATE_EPOCH, which nix-shell sets.
import sys, os
from fontTools.ttLib import TTFont
from fontTools.varLib import instancer

src, out = sys.argv[1:3]
os.makedirs(out, exist_ok=True)
LABELS = {
    400: "Regular",
    450: "W450",
    500: "Medium",
    600: "SemiBold",
    700: "Bold",
    800: "ExtraBold",
}

VARIABLE_JOBS = {
    "alegreya": ("Alegreya", [400, 450, 500, 600, 700, 800], ("normal", "italic")),
}

STATIC_JOBS = {
    "alegreya-sc": ("Alegreya SC", [400, 500], ("normal",)),
    "courier-prime": ("Courier Prime", [400, 700], ("normal", "italic")),
}


def finalize_face(font, fam, w, style, out_path):
    name = font["name"]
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
    font["OS/2"].usWeightClass = w
    fs = font["OS/2"].fsSelection & ~(0x01 | 0x20 | 0x40)
    mac = font["head"].macStyle & ~3
    if w == 700:
        fs |= 0x20
        mac |= 1
    if italic:
        fs |= 0x01
        mac |= 2
    if w != 700 and not italic:
        fs |= 0x40
    font["OS/2"].fsSelection = fs
    font["head"].macStyle = mac
    font.save(out_path)
    print(out_path, os.path.getsize(out_path))


for slug, (fam, weights, styles) in VARIABLE_JOBS.items():
    for style in styles:
        path = f"{src}/{slug}-latin-wght-{style}.woff2"
        for w in weights:
            f = TTFont(path)
            f.flavor = None
            inst = instancer.instantiateVariableFont(f, {"wght": w}, updateFontNames=False)
            finalize_face(inst, fam, w, style, f"{out}/{slug}-{w}-{style}.ttf")

for slug, (fam, weights, styles) in STATIC_JOBS.items():
    for style in styles:
        for w in weights:
            path = f"{src}/{slug}-latin-{w}-{style}.woff2"
            f = TTFont(path)
            f.flavor = None
            finalize_face(f, fam, w, style, f"{out}/{slug}-{w}-{style}.ttf")
