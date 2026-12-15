# Fonts

`static/` holds 18 static TTFs:
- Alegreya: weights 400, 450, 500, 600, 700, 800, normal and italic (12 files).
- Alegreya SC: weights 400 and 500, normal (2 files).
- Courier Prime: weights 400 and 700, normal and italic (4 files).

gpui's Linux text system never sets variable font axes, so variable weights are instanced ahead of time and static woff2 faces are converted to TTF.
They are generated, not edited. To regenerate, place the 8 `*-latin-*.woff2` files into one directory and run:

    nix-shell -p 'python3.withPackages (p: [p.fonttools p.brotli])' --run \
      "python3 make_fonts.py <woff2 dir> static"

`make_fonts.py` gives each face its own full name and PostScript name (`Alegreya-Medium`, `Alegreya-SemiBoldItalic`, `Alegreya-W450`, `AlegreyaSC-Medium`, `CourierPrime-BoldItalic`), because CoreText and DirectWrite identify faces by them. The output is byte-identical only under nix-shell, which sets `SOURCE_DATE_EPOCH`.
All three families are SIL OFL 1.1.
