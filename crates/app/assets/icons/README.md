# Icons

`lucide/` holds the 60 Lucide icons Duragon draws, extracted from `lucide-svelte` 1.0.1 with each icon's primary spec `stroke-width` baked in (1.5–1.8 instead of gpui-kit-assets' uniform 2.0).

Call sites that need a secondary stroke width for the same glyph (for example `chevron-down` at 1.5 in the sidebar vs 1.6 in the header row vs 1.7 in selects) request it through `ui::icon_with_stroke` or `assets::Assets` (`icons/<slug>@<stroke>.svg`), which substitutes the single `stroke-width` attribute without duplicating path geometry.

They are generated, not hand-edited. To regenerate from the repo's `node_modules`:

    node make_icons.mjs ../../../../../node_modules/lucide-svelte .

Lucide is ISC-licensed (with Feather-derived icons under MIT): see `LICENSE`.
