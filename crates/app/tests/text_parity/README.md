# Text-layout parity fixtures (G2)

`../text_parity.rs` compares gpui's layout with WebKitGTK's on the same text.

- `corpus.json`: 47 paragraphs. 12 are the user's notes, 4 are the rich-content fixture, and 31 are long prose paragraphs from the parity spec. The set is frozen, so the numbers do not move when the spec changes.
- `webkit.json`: what WebKitGTK 2.54 measured for them, at 16px Instrument Sans, `-0.004em`, line-height 1.8 and a 690px column (the app's own CSS and fonts). It also has the line tops of a 37-line code block at 13.5px and line-height 1.6.
- `webkit/gen.mjs` builds `webkit/measure.html`. `webkit/run.js` loads a page offscreen in WebKitGTK and prints `window.__result`.

Regenerate:

```
cd crates/app/tests/text_parity/webkit && node gen.mjs
WEBKIT_DISABLE_DMABUF_RENDERER=1 WEBKIT_DISABLE_COMPOSITING_MODE=1 \
  GI_TYPELIB_PATH=<lib/girepository-1.0 of webkitgtk_4_1, gtk3 and their closure> \
  nix shell nixpkgs#gjs -c gjs run.js "$PWD/measure.html" > ../webkit.json
```

`gen.mjs` reads the fonts from the nearest `node_modules` above the checkout (override with `NODE_MODULES`).
