# hayro 0.8.0, patched for pdfxray

This is [hayro](https://github.com/LaurenzV/hayro) 0.8.0 as published on crates.io
(Apache-2.0 OR MIT, see `LICENSE-APACHE` and `LICENSE-MIT`), with one addition. The workspace
uses it through `[patch.crates-io]`.

## Why

pdfxray emulates how other viewers place what lands between device pixels (see
`crates/pdfxray-render/src/emulate.rs`). That has to happen between the interpreter and the
rasteriser, and upstream keeps both its renderer and the glyphs of a run private, so the hook
cannot be added from outside the crate.

## What changed

- `src/rules.rs` (new): the public `PixelRules` trait. Its methods get device-space geometry just
  before it is rasterised and may move it: fills (how far they overlap, and how a fill without
  area is drawn), strokes (a `DeviceStroke`: width as the PDF asks, before upstream's one-pixel
  minimum, user-space width, dashes, and whether to draw it black), clips, the origins of a
  run's glyphs and their outlines, an image's sample grid, and whether opaque solid-colour
  shapes are drawn aliased. The defaults change nothing.
- `src/lib.rs`: `Renderer` counts the transparency groups open around what it draws, and holds
  the fill `src/path.rs` sets aside.
  `render_into_with`, which is `render_into` with a `PixelRules`. `render_into`
  calls it with rules that change nothing, so it draws exactly as upstream. The rules live in
  `GlobalState`, so soft masks drawn by child renderers get them too.
  `Renderer::rules()` says whether they apply to what is drawn now: not inside a tiling
  pattern's cell, nor to glyph outlines or Type 3 glyph content.
- `src/path.rs`: fills and strokes go through the rules. An opaque, solid-colour, normally blended
  fill or stroke without a soft mask, outside any transparency group, is drawn aliased (coverage
  threshold 127) when the rules ask. A fill's overlap is a stroke of the same path and paint,
  twice the overlap wide. `draw_rect` becomes a path when rules apply. A fill without area, and
  the 0.001-wide stroke hayro-interpret draws in place of a fill with flat bounds (pdf.js issue
  4260), are drawn as a 1 pixel line at the rules' opacity when they give one. When rules apply, a
  solid-colour fill without a soft mask is held back until the next call to the renderer
  (`PendingFill`, `Renderer::flush_fill`), which tells the rules whether the same path is stroked
  right after it, as the `B` operators paint (`PixelRules::fill`'s `stroked`). Every `Device`
  method draws the held-back fill first, and so does an internal `FillAndStroke` before its
  stroke; so do the end of `render_into_with` and of a soft mask's drawing (`src/mask.rs`).
- `src/clip.rs`: clip paths and clip rectangles go through the rules.
- `src/glyph.rs`: each run's glyph transforms are computed once, moved to the origins the rules
  give (told the run's size across, device pixels an em along its first glyph's x axis), and used
  wherever the run's own transforms were; a run of Type 3 glyphs stays where it is. A glyph's
  outline is the one the rules give for its device transform (`PixelRules::glyph_outline`, a
  hinted outline), when they give one. A stroked Type 3 glyph's content is drawn without the
  rules, as a filled one's is.
- `src/image.rs`: an image's transform goes through the rules.
- `src/mask.rs`: `GlobalState` has a lifetime.
- `Cargo.toml`: the example (not shipped) is dropped.

## Updating

Copy the new release's `src`, `Cargo.toml`, licences and README over this directory, then apply
the changes above again. `diff -ru` against the registry copy shows them.
