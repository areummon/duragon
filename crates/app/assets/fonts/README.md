# Fonts

`static/` holds 20 static TTFs: Newsreader and Instrument Sans, weights 400, 420, 500, 600 and 700, normal and italic.
gpui's Linux text system never sets variable font axes, so the weights are instanced ahead of time.
They are generated, not edited. To regenerate, copy the four `*-latin-wght-*.woff2` files from `node_modules/@fontsource-variable/{newsreader,instrument-sans}/files` (the ones the Tauri app ships) into one directory:

    nix-shell -p 'python3.withPackages (p: [p.fonttools p.brotli])' --run \
      "python3 make_fonts.py <woff2 dir> static"

`make_fonts.py` expects the four `*-latin-wght-{normal,italic}.woff2` files of both families in one directory. It gives each face its own full name and PostScript name (`InstrumentSans-Medium`, `Newsreader-SemiBoldItalic`, and `W420` for the in-between weight), because CoreText and DirectWrite identify faces by them. The output is byte-identical only under nix-shell, which sets `SOURCE_DATE_EPOCH`.
Both families are SIL OFL 1.1: see `Newsreader-OFL.txt` and `InstrumentSans-OFL.txt`.
