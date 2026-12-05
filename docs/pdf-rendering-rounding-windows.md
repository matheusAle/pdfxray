# PDF Rendering: Rounding & Pixel Snapping on Windows

Reference for how Adobe Acrobat and Chromium (PDFium) convert PDF coordinates to
screen pixels on Windows. Covers the full pipeline from PDF user-space to device
pixels, including zoom, DPI, rounding strategies, gap prevention, text
positioning, sub-pixel compositing, thin line handling, and transparency groups.

Target use: emulating per-viewer rendering behavior in pdfxray.

---

## Coordinate Spaces

PDF defines content in **user space**: 1 unit = 1/72 inch, origin at the
bottom-left corner, Y-axis pointing up.

Screen devices use **device space**: origin at the top-left corner, Y-axis
pointing down, measured in pixels.

Every renderer must bridge these two spaces through an affine transformation
matrix (the CTM — Current Transformation Matrix) that encodes translation,
rotation, scaling, and the Y-axis flip.

---

## 1. Adobe Acrobat (AGM + CoolType)

### 1.1 Engine Architecture

Adobe's rendering stack has three layers:

| Layer | Component | Role |
|---|---|---|
| 2D graphics | **AGM** (Adobe Graphics Manager) | Path filling, stroking, image compositing, color management |
| Text | **CoolType** | Glyph rasterization, hinting, text layout |
| Compositing | **CompositorDX9** / **CompositorCPU** | Final compositing via DirectX 9 GPU shaders or CPU fallback, with GDI interop |

AGM also has a full **GDI backend** (`WinGDIPort`, `WinGDIGState`,
`GDIBitmapDeviceController`) used for printing and as a fallback when the DX9
path is unavailable.

### 1.2 Coordinate Precision

AGM uses **two coordinate precisions** simultaneously, selected by output
resolution:

| Type | Width | Template Params | Use |
|---|---|---|---|
| `BRVInt16Rect` | 16-bit signed integer | `F`, `G` | Low-resolution screen rendering |
| `BRVIntCoordRect` | 32-bit integer | `H`, `I` | High-resolution and print rendering |

Every scanline rasterizer class (`TAGMRun`, `TAGMRunScanline`,
`TAGMRunRepeatedScanline`, `TAGMRunNonBinaryRect`, etc.) is
**dual-instantiated** as C++ templates for both precisions. The engine picks
which instantiation to use based on the current `DeviceResolution`.

For glyph outlines, CoolType uses a separate `BRVFixedMatrix` (16.16
fixed-point) alongside a `BRVCoordMatrix` (floating-point). The fixed-point
path is used inside the CFF hinter where fractional precision matters for stem
alignment.

### 1.3 Resolution Model

Adobe uses a **discrete resolution table**, not continuous scaling:

- `DeviceResolutionList` — a set of known resolution values
- `DeviceResolutionSelector` — picks the closest entry from the list
- `MinDeviceResolution` — enforced floor; the engine never renders below this
- `DefaultResolution` — fallback when resolution cannot be determined (300 DPI
  for print)

For print output, resolution comes from the printer HDC via `GetDeviceCaps`.
For screen output, the resolution is derived from the display but quantized to
the discrete table.

**Feature thresholds** switch rendering behavior at specific `DevicePixelSize`
values:

| Threshold | Controls |
|---|---|
| `ATCThreshold` | Adobe Type Composer — switches text composition strategy |
| `CIDThreshold` | CID font rendering mode |
| `TrueTypeThreshold` | TrueType rasterization mode (outline vs bitmap) |
| `ConvertAllDashes` | Whether dash patterns are converted to explicit geometry |

These thresholds mean rendering is **not a smooth function of zoom** — behavior
changes abruptly when crossing a threshold boundary.

### 1.4 Snap-to-Device System

AGM implements explicit device-pixel snapping with three mechanisms:

#### 1.4.1 snap_to_device

A coordinate snapping mode that aligns computed positions to exact device
pixels. Controlled by a tolerance:

- **`SnapToPureTolerance = 0.0001`** — when a device-space coordinate is within
  ±0.0001 of an integer pixel, it is rounded to that exact integer.

This tolerance is very tight. At most zoom/DPI combinations, coordinates land
further than 0.0001 from integer pixels and **are not snapped**. The result is
inconsistent: some elements snap and others don't, depending on where they land
after the matrix transform. This inconsistency is most visible at intermediate
zoom levels.

#### 1.4.2 PixelOverlap

- **`PixelOverlap = 0.01`** — adjacent filled regions are allowed to overlap by
  0.01 device pixels.

This prevents hairline gaps between touching shapes. Without it, floating-point
precision limits in the affine transform can produce sub-pixel gaps between
regions that should be seamless.

However, the overlap is fixed at 0.01 regardless of zoom level. At high zoom
the overlap becomes visible as a darkened seam where two fills composite over
each other.

#### 1.4.3 RoundOffsetCallback

A callback mechanism (`RoundOffsetCallback`) that lets different rendering
contexts supply their own rounding function. This means the rounding strategy
is not globally fixed — it varies depending on what is being rendered and
through which port.

### 1.5 Stroke Adjustment

AGM implements the PostScript `setstrokeadjust` operator:

When stroke adjustment is enabled, thin strokes are widened so their edges land
on device pixel boundaries. A 0.5-point line that would straddle two pixels is
widened to fill one full pixel.

Related API:
- `AGMPortSetStrokeAdjustProc` — per-port callback to control stroke adjustment
- `setstrokeadjust` / `currentstrokeadjust` — PostScript operators embedded in
  AGM's interpreter

**Artifact**: at certain zoom levels, a thin line renders as 1 device pixel;
at the next zoom step, the same line jumps to 2 pixels. This produces visible
"breathing" of line weights during zoom transitions.

### 1.6 Text Grid

AGM has a separate grid system for text:

- `AGMPortSetTextGridSizeProc` — sets the text positioning grid size per port

Text characters can be snapped to a grid that differs from the graphics
coordinate grid. This improves text readability at screen resolutions by
aligning baselines and character origins to consistent positions, at the cost
of exact PDF-specified positioning.

### 1.7 Text Rendering (CoolType)

CoolType implements a proprietary CFF/Type1 hinting engine with the full
PostScript hinting vocabulary:

- **Alignment zones**: BlueValues, OtherBlues, FamilyOtherBlues
- **Zone control**: BlueScale, BlueShift, BlueFuzz
- **Stem widths**: StdHW, StdVW, StemSnapH, StemSnapV
- **Force bold**: ForceBold, ForceBoldThreshold
- **Language**: LanguageGroup, ExpansionFactor

The hinter uses `CFFHinter` with a histogram-based stem detector (`HistValue`)
that analyzes stem widths across the font to find the most common widths and
snap stems to consistent device-pixel widths.

#### Glyph Advance Rounding

Glyph advance widths are rounded with a zero-guard:

```
dX round dup 0 ne   — round X advance; keep only if non-zero
dY round dup 0 ne   — round Y advance; keep only if non-zero
```

This prevents a small advance from rounding to zero (which would stack glyphs
on top of each other). If rounding would produce zero, the unrounded value is
used instead.

#### Anti-Aliasing

CoolType uses multiple patented AA algorithms that are **selected dynamically
per-glyph** based on size, resolution, and context:

| Algorithm | Behavior |
|---|---|
| Dynamic AA Selection | Per-glyph choice of AA method based on context |
| Anisotropic AA | Different smoothing in X vs Y directions |
| Contrast Adjustment | Per-glyph contrast tuning in the AA output |
| Glyph Darkening | Edge-detection-based darkening to improve perceived weight |
| LCD Down-sampling | Sub-pixel rendering optimized for LCD panels |
| Hinted Stem Placement | Stems placed on a high-resolution sub-pixel grid, then down-sampled |
| Improved Hinting Policy | Modified hinting behavior specifically for anti-aliased output |

### 1.8 GPU Compositing

AGM composites through DirectX 9 GPU shaders when available:

- Color-managed compositing: CMYK → XYZ → RGB transform chains run as GPU
  shader programs (`GEPShader_TexColor_*_CMYKtoXYZACE_*_XYZtoMatrixRGBACE_*`)
- Spot color handling on GPU
- Highlight and XOR blend modes as shaders
- `CompositorDX9::StartGDICompositing()` — hybrid path that composites GPU
  output with GDI elements

The DX9 → GDI handoff is a known source of compositing seams at layer
boundaries when the GPU and GDI sub-images don't align to the same pixel grid.

### 1.9 Summary of Adobe Rounding Behavior

```
PDF coordinate
  │
  ├─ CTM transform → device-space float
  │
  ├─ if |device_float - round(device_float)| < 0.0001:
  │     snap to integer pixel  (snap_to_device)
  │
  ├─ if stroke and setstrokeadjust:
  │     widen to nearest pixel boundary
  │
  ├─ if text:
  │     align to TextGridSize
  │     apply CoolType hinting (stems → pixel grid)
  │     round advances with zero-guard
  │
  ├─ if adjacent fill:
  │     extend by 0.01 px overlap  (PixelOverlap)
  │
  └─ select Int16 or IntCoord rasterizer based on DeviceResolution
      │
      └─ scanline rasterization at selected precision
```

---

## 2. Chromium / PDFium

### 2.1 Engine Architecture

| Layer | Component | Role |
|---|---|---|
| 2D graphics | **AGG** (Anti-Grain Geometry) | Software rasterization via `CFX_AggDeviceDriver` |
| Text | **FreeType** | Glyph rasterization (not DirectWrite) |
| PDF viewer | **PDFiumEngine** / **PdfViewWebPlugin** | Zoom, DPI, page↔screen coordinate conversion |

There is an experimental **Skia** backend (`pdf_use_skia`), but it is off by
default and produces measurably different output (notably, glyph X positions
are not rounded to integers).

### 2.2 Coordinate Precision

PDFium uses **single-precision `float`** throughout the rendering pipeline.
Coordinates stay as floats through all matrix transforms and are converted to
integers only at the final rasterization step.

The primary rect type is `CFX_FloatRect` (four `float` members: left, bottom,
right, top). Integer rects use `FX_RECT` (four `int` members).

### 2.3 Zoom and DPI

The effective device scale is a continuous multiplication:

```
effective_scale = zoom × device_scale_factor
```

Where:
- `zoom` — the user's chosen zoom level (1.0 = 100%)
- `device_scale_factor` — Windows DPI divided by 96

DPI detection (`ui/display/win/dpi.cc`):

```
device_scale_factor = GetDeviceCaps(hdc, LOGPIXELSX) / 96.0
```

This value is:
- Read once and **cached for the process lifetime**
- The same for all monitors (**no per-monitor DPI** in the PDF path)
- Overridable with `--force-device-scale-factor=X`

Page dimensions in device pixels:

```
device_width  = page_width_pts  × effective_scale / 72
device_height = page_height_pts × effective_scale / 72
```

The viewport↔screen conversion multiplies/divides by `device_scale_` — there
is no discrete resolution table or threshold switching.

### 2.4 The Transformation Pipeline

```
PDF user space (points, Y-up)
  │
  ├─ object's own CTM (cm operator in content stream)
  │
  ├─ page MediaBox / CropBox mapping
  │
  ├─ CPDF_RenderStatus: object2device matrix
  │   (each object multiplies its local matrix into object2device)
  │
  ├─ Form XObjects: form_matrix × object2device, recurse
  │
  └─ CFX_RenderDevice / CFX_AggDeviceDriver
      │
      └─ device bitmap (integer pixels)
```

The `object2device` matrix is a standard 2D affine `[a b c d e f]`. Every page
object's local matrix is composed into it before drawing. Form XObjects
multiply their form matrix in recursively. Text with a non-identity text matrix
gets the CTM's inverse applied before combining.

### 2.5 Float-to-Integer Rounding

PDFium provides **four** methods on `CFX_FloatRect` to convert to integer
coordinates:

#### 2.5.1 GetOuterRect() — Expansion

```
left   = floor(left)
bottom = floor(bottom)
right  = ceil(right)
top    = ceil(top)
```

The integer rect **fully contains** the float rect. Used for clipping regions
and dirty-rect computation.

#### 2.5.2 GetInnerRect() — Contraction

```
left   = ceil(left)
bottom = ceil(bottom)
right  = floor(right)
top    = floor(top)
```

The integer rect **fits inside** the float rect. Used for content boundary
computation.

#### 2.5.3 ToFxRect() — Truncation (legacy)

```
left   = (int)left    // truncate toward zero
bottom = (int)bottom
right  = (int)right
top    = (int)top
```

The PDFium source warns: *"may introduce rounding errors that are visible to
users as off-by-one pixels/lines."*

#### 2.5.4 ToRoundedFxRect() — Round (legacy)

```
left   = roundf(left)
bottom = roundf(bottom)
right  = roundf(right)
top    = roundf(top)
```

Same warning as `ToFxRect()`. Both legacy methods can produce rects where the
integer width/height differs from `ceil(float_width)`, causing off-by-one
rendering.

#### 2.5.5 MatchFloatRange() — Span Preservation

A helper that converts a float range `[start, start+length]` to integers while
preserving the span:

1. Integer length = `ceil(float_length)`
2. Integer start = `floor(start)` or `ceil(start)`, whichever produces the
   smaller rounding error

This is used for image destination rects and avoids the common problem where
independently rounding start and end produces an integer span that is 1 pixel
too wide or too narrow.

### 2.6 No Snap-to-Device

PDFium has **no equivalent** of Adobe's `snap_to_device`, `PixelOverlap`, or
`setstrokeadjust`. Coordinates are transformed through the matrix as floats
and converted to integers at the rasterization boundary using one of the four
methods above.

There is no tolerance-based snapping, no overlap compensation for adjacent
fills, and no automatic stroke widening.

> **Measured (pdfxray, PDFium 158.0.8125.0 and pypdfium2's 133.0.6899.0).** A closed,
> axis-aligned rectangle filled without a stroke is not anti-aliased: it covers whole pixels,
> its length rounded up (one pixel at least), from its `GetOuterRect` less the edge pixel it
> covers least when that is one too many (the far edge on a tie). Rectangles that meet between
> two pixels therefore leave no seam. A rectangle left open after its fourth corner, or filled
> and stroked together (`B`), is drawn anti-aliased like any path. pdfxray's emulation follows
> this (`filled_rect` in `crates/pdfxray-render/src/emulate.rs`).

### 2.7 Dirty Rect Strategy

PDFium converts dirty regions from page space to screen space (never the
reverse). The source documents that inverting the transform (screen→page→screen
round-trip) would leave dirty pixels or shift text by a pixel at certain zoom
levels.

### 2.8 Image Scaling

Image destination dimensions use `ceil()` on the matrix scale components:

```
dest_width  = ceil(hypotf(matrix.a, matrix.b))
dest_height = ceil(hypotf(matrix.c, matrix.d))
```

Images always round **up** in size. This prevents clipping at the cost of a
potential 1-pixel overshoot.

### 2.9 Text Rendering (FreeType)

PDFium uses FreeType for glyph rasterization with standard autohinting (not
DirectWrite or ClearType).

#### Glyph Position Rounding

| AA Mode | X position | Y position |
|---|---|---|
| Normal (gray-scale) | `round()` | `round()` |
| LCD sub-pixel | `floor()` | `round()` |

In LCD mode, X positions are floored (not rounded) to align with the sub-pixel
grid.

> **Measured (pdfxray).** Grey-scale glyph positions differ from the table and between builds.
> PDFium 133.0.6899.0 (pypdfium2) rounds x to a whole pixel. PDFium 158.0.8125.0 floors x to a
> fraction of a pixel that depends on the run's size across, in device pixels an em along the
> glyphs' x axis (a fifth under 9 px, a quarter under 12, a third under 17, a half under 34, a
> whole pixel from 34 up; `Tz` and a stretched text matrix count), and puts y on the pixel
> boundary below (a half pixel under 9 px). Measured on an opaque bitmap (`FPDFBitmap_BGRx`);
> on one with alpha, x goes to thirds at every size and y is rounded. Type 3 glyphs are not
> moved. The same at scales 1 to 2.5
> and for every glyph tried. pdfxray's emulation follows 158, the newer build. Measured one
> glyph at a time: how `AdjustGlyphSpace` moves the glyphs of a longer run was not measured.

#### Glyph Spacing Drift Compensation

When rendering a run of multiple glyphs, accumulated rounding error in
individual glyph positions causes the last glyph to drift from its intended
position. An `AdjustGlyphSpace` pass runs before bounding-box computation (when
AA is below LCD level and there are multiple glyphs) to redistribute the error
across inter-glyph gaps.

This is a post-hoc correction, not a proactive alignment like Adobe's
TextGridSize.

#### Anti-Aliasing

Standard gray-scale anti-aliasing via FreeType. No dynamic AA selection, no
anisotropic AA, no contrast adjustment, no glyph darkening. LCD sub-pixel
rendering is available but the code noted it "looked ugly" and historically
fell back to normal AA on Windows.

### 2.10 Summary of PDFium Rounding Behavior

```
PDF coordinate
  │
  ├─ CTM transform → device-space float
  │
  ├─ (no snapping, no tolerance check)
  │
  ├─ if clip/dirty rect:
  │     GetOuterRect(): floor-left, ceil-right (expand)
  │
  ├─ if content bounds:
  │     GetInnerRect(): ceil-left, floor-right (contract)
  │
  ├─ if image:
  │     MatchFloatRange() for span preservation
  │     dest dimensions = ceil(scaled size)
  │
  ├─ if text:
  │     glyph X = round() [normal] or floor() [LCD]
  │     glyph Y = round()
  │     AdjustGlyphSpace for multi-glyph drift
  │
  ├─ if legacy code path:
  │     ToFxRect() truncation or ToRoundedFxRect() rounding
  │     (known off-by-one bugs)
  │
  └─ AGG software rasterization
```

---

## 3. Side-by-Side Comparison

| Aspect | Adobe Acrobat | Chromium / PDFium |
|---|---|---|
| **Internal precision** | Dual: Int16 + IntCoord (resolution-selected) + fixed-point for glyphs | Single `float` throughout |
| **Resolution model** | Discrete table (`DeviceResolutionList`) with threshold-based feature switching | Continuous `zoom × device_scale_factor` |
| **Per-monitor DPI** | Unknown (not observable from static analysis) | Not supported in PDF path |
| **Device snapping** | `snap_to_device` with SnapToPureTolerance = 0.0001 | None |
| **Gap prevention** | PixelOverlap = 0.01 px overlap between adjacent fills | None |
| **Stroke adjustment** | PostScript `setstrokeadjust` — widens thin strokes to pixel boundaries | Not implemented |
| **Text grid** | Separate TextGridSize for text positioning | Same rounding as graphics |
| **Rect rounding (expand)** | Not directly observable | `GetOuterRect()`: floor/ceil |
| **Rect rounding (contract)** | Not directly observable | `GetInnerRect()`: ceil/floor |
| **Rect rounding (legacy)** | N/A | `ToFxRect()` truncate / `ToRoundedFxRect()` round — both have off-by-one bugs |
| **Span preservation** | Not directly observable | `MatchFloatRange()`: ceil length, best-fit start |
| **Image dest size** | Not directly observable | `ceil()` — always rounds up |
| **Glyph X rounding** | Hinted stem placement on sub-pixel grid | `round()` normal / `floor()` LCD |
| **Glyph Y rounding** | Hinted via BlueValues/zones | `round()` |
| **Glyph advance rounding** | `round()` with zero-guard (never rounds to 0) | `round()` with `AdjustGlyphSpace` drift compensation |
| **AA strategy** | Dynamic per-glyph selection, anisotropic, contrast-adjusted, edge-darkened | Fixed gray-scale FreeType AA |
| **Hinting engine** | Proprietary CFF hinter with histogram stem detection | FreeType autohinter |
| **GPU compositing** | DirectX 9 shaders (CMYK↔XYZ↔RGB, blend modes) | None (AGG CPU-only) |
| **GDI interop** | Full hybrid path (`WinGDIPort` + DX9 compositor) | None |
| **Min stroke width** | Variable (stroke adjust → 1px or 2px) + Enhance Thin Lines | Hard clamp to 1 device pixel |
| **Zero-area paths** | Not directly observable | 1px at 25% alpha |
| **Adjacent fill gaps** | Prevented by PixelOverlap (0.01px extension) | No prevention — conflation seams |
| **Knockout groups** | Fully implemented (GPU depth buffer + algebraic) | Supported via backdrop bitmap |
| **Alpha model** | Not directly observable | Straight alpha (not premultiplied) |
| **Blend modes** | CPU + DX9 GPU shaders with color management | CPU integer only, per-channel 0–255 |

---

## 4. Known Artifacts Per Viewer

### 4.1 Adobe Acrobat

- **Line weight jumping**: `setstrokeadjust` causes thin lines to jump between
  1px and 2px at certain zoom levels. A 0.5pt line renders as 1px when its
  center is near a pixel boundary, then 2px when it straddles two pixels.

- **Inconsistent snapping**: `SnapToPureTolerance = 0.0001` is so tight that
  most coordinates don't qualify for snapping. Elements that happen to land
  within tolerance snap crisply; neighboring elements that don't land within
  tolerance stay at fractional positions. The inconsistency is most visible at
  intermediate zoom levels.

- **Resolution threshold jumps**: when zooming crosses a `DevicePixelSize`
  threshold (ATCThreshold, CIDThreshold, TrueTypeThreshold), rendering behavior
  changes abruptly — text may reflow slightly, dash patterns may change, or
  font rendering mode may switch.

- **Compositing seams**: the DX9↔GDI handoff in hybrid compositing can produce
  visible seams where GPU-composited regions meet GDI-rendered regions, if
  their pixel grids don't align exactly.

- **Overlap darkening**: `PixelOverlap = 0.01` prevents gaps but produces
  faintly visible dark seams at high zoom where the overlapping fill regions
  are both composited.

### 4.2 Chromium / PDFium

- **Hairline gaps**: no `PixelOverlap` compensation. Adjacent fills that share
  an edge in PDF space can produce a 1-pixel gap when their shared edge rounds
  to different integer positions from each side.

- **Off-by-one rects**: the `ToFxRect()` and `ToRoundedFxRect()` legacy paths
  produce integer rects that are 1 pixel too wide or too narrow at specific
  coordinate values.

- **Glyph drift**: accumulated rounding error across a text run shifts the last
  characters. `AdjustGlyphSpace` compensates but distributes the error across
  inter-glyph gaps rather than eliminating it, producing slightly uneven
  spacing.

- **No stroke adjustment**: thin lines render at whatever fractional width the
  matrix produces. A 0.25pt line can render as a faint anti-aliased smear
  rather than a crisp 1px line.

- **Consistent but imprecise**: because there's no snapping or threshold
  switching, artifacts are gradual and predictable. No sudden jumps during
  zoom.

---

## 5. Thin Lines (Below 0.25pt)

The PDF specification (ISO 32000, §10.6.5) defines a zero-width stroke as "the
thinnest line that can be rendered at device resolution: 1 device pixel wide."
The `SA` (stroke adjust) flag in the graphics state allows renderers to
compensate for rasterization effects on thin lines, with the actual rendered
width allowed to differ from the requested width by up to **2 device pixels**.

### 5.1 Adobe Acrobat

Adobe handles thin lines through three independent layers:

#### 5.1.1 Stroke Adjustment (AGM Core)

The `setstrokeadjust` operator widens thin strokes so their edges land on
device pixel boundaries. A 0.25pt stroke that would render as ~0.33px is
widened to exactly 1.0 device pixels. The widening is directional: the stroke
center stays at its computed position, but edges are pushed to the nearest
pixel boundaries.

This causes the **line-weight jumping** artifact: as zoom changes, a thin line
alternates between 1px and 2px depending on where its center falls relative to
the pixel grid.

#### 5.1.2 Enhance Thin Lines (Viewer Setting)

A display-only post-processing effect controlled by Preferences → Page Display
→ Rendering → "Enhance thin lines":

- **Trigger**: activates when the stroke width is less than 1 PDF user unit
  (1/72 inch = 1pt) — this is in PDF coordinate space, not device pixels
- **Effect**: forces all qualifying strokes to render as solid 1-pixel black
  lines, regardless of zoom or AA settings
- **Scope**: screen display only — does not affect print output
- **Color behavior**: most predictable for black strokes; gray and colored thin
  lines may render inconsistently

#### 5.1.3 Line Weights View (Ctrl+5)

A display toggle separate from Enhance Thin Lines:

| Line Weights | Effect |
|---|---|
| Off (default) | All strokes render at 1 pixel regardless of defined width |
| On | Strokes render at their true defined width, scaled by zoom |

When Line Weights is off, stroke width is purely cosmetic on screen — a 0.1pt
and a 3pt line look identical.

#### 5.1.4 DevicePixelSize Thresholds

AGM switches behavior at discrete thresholds based on device pixel size:

- `ConvertAllDashes` — below this threshold, all dash patterns convert to
  explicit geometry (prevents invisible dashes at low zoom)
- `ATCThreshold` — text composition strategy change
- `TrueTypeThreshold` — rasterization mode switch (outline vs bitmap)

#### 5.1.5 Fix Hairlines (Preflight Tool)

Acrobat Pro offers Tools → Print Production → Fix Hairlines, which **modifies
the PDF itself**: replaces zero-width and very thin strokes with a specified
minimum width. This is a destructive file operation, not a rendering
adjustment.

### 5.2 Chromium / PDFium

#### 5.2.1 Minimum Width Clamping

The AGG backend enforces a hard minimum of 1 device pixel:

```
width = max(line_width × scale, 1.0 / average_device_scale)
```

Any stroke narrower than 1 device pixel is clamped to 1 device pixel. A 0.1pt
line at 100% zoom (where it would be ~0.13 device pixels) renders identically
to a 0.5pt line — both are clamped to 1px.

There is no gradual thinning: the line is widened to 1px, not rendered as a
faint fractional-coverage stroke.

#### 5.2.2 Zero-Area Paths (Thin Flag)

Degenerate paths that enclose zero area (lines drawn A→B→A, two-point paths)
are detected and flagged as "thin." These render as 1-pixel lines at **25%
opacity**:

```
stroke_alpha = fill_alpha >> 2   // quarter the alpha
```

Degenerate line segments (move-to then line-to the same point) are nudged by
+1 pixel in X to prevent them from vanishing.

#### 5.2.3 Stroke Adjustment

PDFium reads the PDF `SA` flag but implements only **endpoint snapping**: line
endpoints are shifted to pixel centers:

```
point.x = int(point.x) + 0.5
point.y = int(point.y) + 0.5
```

There is no widening of thin strokes and no snap-to-grid for stroke edges.

#### 5.2.4 Dash Pattern Collapse

- Dash cycles shorter than 0.1 device pixels are drawn as solid lines
- Individual dash segments below 0.000001 are replaced with 0.1

### 5.3 Comparison: Sub-0.25pt Lines

| Stroke width | Adobe Acrobat (Enhance ON) | Adobe Acrobat (Enhance OFF, Line Weights OFF) | Chromium / PDFium |
|---|---|---|---|
| 0pt (hairline) | 1px solid black | 1px constant | 1px solid |
| 0.1pt (~0.13px at 96dpi) | 1px solid black | 1px constant | 1px solid (clamped) |
| 0.25pt (~0.33px at 96dpi) | 1px solid black | 1px constant | 1px solid (clamped) |
| 0.5pt (~0.67px at 96dpi) | 1px or 2px (stroke adjust boundary) | 1px constant | 1px solid (clamped) |
| 0.75pt (~1.0px at 96dpi) | 1px or 2px (grid alignment) | 1px constant | 1px (natural width) |
| 1.0pt (~1.33px at 96dpi) | 1-2px stroke-adjusted | 1px constant | 1-2px with AA edges |
| Print output | True defined width (all modes) | True defined width | True defined width |

PDFium produces a **hard floor** at 1 device pixel — all sub-pixel strokes
look identical. Adobe's system produces variable widths (1px or 2px) for the
same stroke depending on zoom level and pixel-grid alignment.

---

## 6. Sub-Pixel Compositing and Overlay

### 6.1 The Conflation Problem

When two anti-aliased shapes share an edge, sequential compositing produces
**conflation artifacts** (seam artifacts):

1. Shape A covers 70% of a pixel. Composited: `dest = src_A × 0.7 + bg × 0.3`
2. Shape B covers the remaining 70% from the other side. Composited:
   `dest = src_B × 0.7 + prev_dest × 0.3`

The two 70% coverages don't add to 100% — they multiply, leaving a visible
seam where the background bleeds through. This is inherent to any rasterizer
that composites shapes independently.

### 6.2 Adobe Acrobat

#### 6.2.1 PixelOverlap Gap Prevention

Adjacent filled regions are extended by `PixelOverlap = 0.01` device pixels
past their mathematical boundary. At the shared edge, coverage values sum to
slightly over 100%, eliminating hairline gaps.

**Trade-off**: at high zoom, the overlap becomes a faintly visible dark seam
where two fills composite over each other.

#### 6.2.2 GPU Compositing (DX9)

Color-managed compositing runs as DirectX 9 pixel shaders:

- CMYK → XYZ → RGB transform chains as shader programs
- Spot color handling on GPU
- Highlight and XOR blend modes as custom HLSL shaders
- `CompositorDX9::StartGDICompositing()` — hybrid GPU+GDI path

The DX9 → GDI handoff can produce compositing seams at layer boundaries when
the GPU and GDI sub-images don't align to the same pixel grid.

#### 6.2.3 Knockout Groups

Fully implemented via two GPU techniques:

- **Depth-buffer method**: each object in the knockout group gets a z-value;
  the GPU z-test ensures only the highest-priority object contributes at each
  pixel, with sub-pixel coverage at MSAA sample level (typically 8 samples)
- **Non-MSAA method**: algebraic per-pixel approach that avoids the 8-sub-pixel
  limitation of MSAA

On CPU fallback, knockout composites each object with the group's initial
backdrop rather than the accumulated stack.

### 6.3 Chromium / PDFium

#### 6.3.1 Coverage Model

AGG's `rasterizer_scanline_aa` produces area-based coverage values (0–255) per
pixel. Each cell accumulates an area (sub-pixel area contribution) and a cover
(running winding-number contribution). Final coverage:

```
alpha = calculate_alpha((cover << (poly_subpixel_shift + 1)) - area)
```

Where `poly_subpixel_shift` = 8 (256 sub-pixel positions per pixel).

**Compositing per pixel:**

```
source_alpha = object_alpha × coverage × clip_mask / 255 / 255

if coverage == 255:     // fully covered — fast path
    write source color directly
else:                   // partially covered
    AlphaMerge(dest, src, source_alpha)

dest_alpha = dest_alpha + src_alpha - dest_alpha × src_alpha / 255
```

Two shapes that each cover 50% of the same pixel are composited sequentially
(shape 1 at 50%, then shape 2 at 50% over the result), not as a single 100%
operation. This is **coverage-modulated alpha compositing**, not analytic area
compositing.

#### 6.3.2 No Adjacent Fill Gap Prevention

PDFium has no equivalent of `PixelOverlap`. Adjacent fills with anti-aliased
edges will show conflation seams at their shared boundary. Rectangles filled on
their own are the exception: they cover whole pixels (see the measured note in
section 2.6), so they leave no seam.

#### 6.3.3 Fill+Stroke Overlap Handling

When a path is both filled and stroked with semi-transparent stroke,
`DrawFillStrokePath` composites them into an offscreen bitmap with
`group_knockout=true`, then composites the result once. This prevents the
stroke from double-blending over the fill — but only for the same path's fill
and stroke, not for adjacent paths.

#### 6.3.4 Image Edge Snapping

Axis-aligned image edges are snapped to the pixel grid. This avoids partial
coverage at image boundaries, preventing image-to-image seams.

#### 6.3.5 Transparency Groups

**Isolated groups**: rendered into an offscreen BGRA bitmap with transparent
backdrop, then composited back to the device with soft mask, text clip mask,
and group alpha applied.

**Non-isolated groups**: device pixels are cloned as the initial backdrop; the
group renders on top, and the result replaces the original region.

**Knockout groups**: supported via a `group_knockout_` flag and backdrop
bitmap. Each object composites with the group's initial backdrop rather than
the accumulated stack.

#### 6.3.6 Blend Modes

All separable blend modes operate per-channel on integer values 0–255:

| Mode | Formula (b = back, s = src) |
|---|---|
| Normal | `s` |
| Multiply | `s × b / 255` |
| Screen | `s + b - s × b / 255` |
| Overlay | `HardLight(s, b)` (args swapped) |
| Darken | `min(s, b)` |
| Lighten | `max(s, b)` |
| ColorDodge | `s == 255 ? 255 : min(b × 255 / (255 - s), 255)` |
| ColorBurn | `s == 0 ? 0 : 255 - min((255 - b) × 255 / s, 255)` |
| HardLight | `s < 128 ? s × b × 2 / 255 : Screen(b, 2s - 255)` |
| SoftLight | `s < 128 ? b - (255-2s) × b × (255-b) / 255² : b + (2s-255) × (√LUT[b] - b) / 255` |
| Difference | `abs(b - s)` |
| Exclusion | `b + s - 2 × b × s / 255` |

Non-separable modes (Hue, Saturation, Color, Luminosity) use
`Lum(c) = (R×30 + G×59 + B×11) / 100` with SetLum/SetSat helpers.

Compositing after blending:

```
blended = Blend(mode, backdrop, source)
result_alpha = back_alpha + src_alpha - back_alpha × src_alpha / 255
mix_ratio = src_alpha × 255 / result_alpha
result = AlphaMerge(backdrop, blended, mix_ratio)
```

#### 6.3.7 Alpha Model

PDFium uses **straight alpha** (not premultiplied). Chromium historically
mishandled this as premultiplied, causing color errors at transparent edges.
This was fixed but is worth noting for emulation accuracy.

### 6.4 Comparison: Sub-Pixel Compositing

| Aspect | Adobe Acrobat | Chromium / PDFium |
|---|---|---|
| **Adjacent fill seams** | Prevented by PixelOverlap (0.01px extension) | No prevention — conflation artifacts occur |
| **Fill+stroke same path** | Drawn together (knockout within path) | Offscreen knockout bitmap when stroke is semi-transparent |
| **Image edges** | Not directly observable | Snapped to pixel grid — no partial coverage |
| **Knockout groups** | Fully implemented (GPU depth buffer or algebraic) | Supported via backdrop bitmap |
| **Isolated groups** | Full spec compliance | Offscreen BGRA bitmap |
| **Non-isolated groups** | Backdrop inherited from parent | Backdrop cloned from device |
| **Blend execution** | CPU integer + DX9 GPU shaders with color management | CPU integer only (AGG) |
| **Alpha model** | Not directly observable | Straight alpha |
| **GPU compositing** | DX9 pixel shaders | None |

---


## 7. Content Stream Parsing and Paint Order

### 7.1 The PDF Painter's Model

The PDF specification (ISO 32000) defines a **strict sequential painter's
model**: objects in a content stream are painted in the order they appear, each
new object on top of everything already there. There is no z-ordering attribute
and no draw-order property — position in the byte stream is the only ordering
mechanism.

Key rules from the spec:

- **Fill-and-stroke** (`B`/`B*`) is a single atomic operation: fill first,
  stroke on top, no visible seam between them.
- **q/Q** (save/restore) affect the graphics state stack but do not change
  paint order. Objects painted between q and Q are still in sequence; Q only
  restores the CTM, color, clip, etc.
- **Annotations** are painted after all page content. Their stacking follows
  the page's `/Annots` array order (first entry = bottommost).

### 7.2 Chromium / PDFium: Immediate-Mode Sequential Rendering

PDFium uses a **two-phase immediate-mode pipeline**: parse into a flat display
list, then paint it in order. There is no scene graph, no render tree, and no
reordering at any point.

#### Phase 1: Parse → Display List

`CPDF_StreamContentParser` tokenizes the content stream and dispatches each
operator through a handler lookup table. Each paint operator creates a page
object and appends it to a `std::deque<CPDF_PageObject>`:

- Path operators (`m`, `l`, `c`, `re`) only accumulate points. The path object
  is created and appended when a **paint operator** runs (`f`, `S`, `B`). The
  object exists in the list at the position of its paint operator, not its
  first move-to.
- Text operators (`Tj`, `TJ`) each create a separate `TextObject`.
- Image `Do` creates an `ImageObject`.
- Form `Do` triggers recursive parsing of the form's content stream into a
  **nested display list** inside the `FormObject`, then appends the form object
  to the parent deque at the `Do` position.
- `q`/`Q` push/pop the parser's running graphics state. They do not create page
  objects or affect the display list.

Multiple content streams (page `/Contents` as array) are concatenated before
parsing. Each object records which stream it came from, but they all go into
one flat deque.

#### Phase 2: Render → Paint

`CPDF_RenderStatus::RenderObjectList` walks the deque with a plain forward
loop:

```
for each object in deque:
    skip if null, inactive, or outside clip rect
    check OCG visibility — skip if hidden
    RenderSingleObject(object)
```

There is no sorting, no batching, no z-ordering. Each object is painted
immediately when reached. Dispatch by type:

- Path → `ProcessPath`
- Text → `ProcessText`
- Image → `ProcessImage`
- Form → `ProcessForm` (creates child `RenderStatus`, recursively calls
  `RenderObjectList` on the form's nested deque)
- Shading → `ProcessShading`

Transparent objects render through an offscreen bitmap that is composited back,
but this does not change the paint order.

**Progressive rendering**: a stop-object mechanism lets Chromium show partial
page results while images decode. The iterator resumes at the exact object
where it paused — no reordering.

**Recursion limit**: nested forms and patterns are guarded by
`kRenderMaxRecursionDepth = 64`. Beyond that, objects are silently skipped.

**Annotations**: painted as a separate layer after page content. The render
context stores layers in a `std::vector` — page content is layer 0,
annotations are subsequent layers. Each layer gets its own device save/restore
bracket.

**OCG visibility**: evaluated at render time, not parse time. Hidden objects
remain in the display list but are skipped during rendering.

### 7.3 Adobe Acrobat: Retained-Mode Graphic Tree with GPU Batching

Adobe builds a **retained-mode graphic tree** (scene graph) from the content
stream before rendering. This is architecturally different from PDFium.

#### The Graphic Tree

The tree has two node types:

- **Graphic Leafs** — individual shapes, paths, text, images
- **Graphic Groups** — containers carrying attributes like transparency,
  clipping, blend modes

Three leaf variants exist (confirmed from binary symbols):

| Class | Description |
|---|---|
| `ExtendedGraphicLeafOneMatrix` | Leaf with a single transform matrix |
| `ExtendedGraphicLeafOneMatrixAlpha` | Leaf with a matrix and alpha value |
| `ExtendedGraphicLeafBatchMatrix` | Multiple objects sharing a transform, batched for GPU |

Tree traversal uses `AGMGraphicIteratorAscend` and
`AGMGraphicIteratorDescend`. Depth-first traversal of the tree corresponds to
the content stream's back-to-front paint order.

#### CPU Reduction Phase

Before GPU rendering, a CPU pass transforms the tree to reduce draw calls:

1. **Batch by rules**: objects are grouped by criteria (e.g. "opaque
   constant-colored paths"). Transparent or gradient objects are excluded from
   batching.
2. **Group by type**: within each batch, same-type objects (e.g. all
   rectangles) are collected.
3. **Representative tessellation**: the first object in each group is
   tessellated to triangles. A metadata buffer stores affine transforms and
   **depth (Z) values** for the rest.
4. **Leaf removal**: other objects' leaves are removed from the tree, leaving
   one representative per group.

#### Paint Order Reordering

**Batching can change the rendering order** from the content stream. To
maintain visual correctness after reordering, each object carries a Z-depth
value. The GPU performs depth tests: at any pixel, occluded portions of
lower-priority objects are discarded.

This is a 2D Z-buffer — conceptually the same as 3D rendering, applied to PDF
content for correctness after paint-order changes.

**Important**: this reordering only affects opaque, constant-colored objects
that can be depth-tested without transparency artifacts. Transparent objects,
gradient fills, and blended objects are **not reordered** — they are rendered
in strict stream order through the transparency group compositing path.

#### GPU Transparency Group Compositing

Three patented methods handle transparency groups on GPU:

1. **Texture atlas method**: frame buffer contents are copied to a texture
   atlas sub-image, the group renders into the cleared area, then the result
   composites back. Nested groups recurse (save parent, render inner, merge).

2. **Single frame buffer method**: background saved to texture, foreground
   rendered in-place, then merged. Avoids GPU context switching.

3. **Knockout via depth buffer**: each object in a knockout group gets a
   Z-value. The depth test ensures only the highest-priority object contributes
   at each pixel, with sub-pixel coverage at MSAA sample level.

#### GDI Fallback Path

When GPU acceleration is off (preference toggle or unsupported hardware), AGM
falls back to `WinGDIPort` / `GDIBitmapDeviceController`. In this path, the
graphic tree is traversed **sequentially without reordering** — closer to
PDFium's behavior, but still operating on the retained tree structure.

#### Progressive Rendering

Acrobat renders progressively in bands or tiles. The graphic tree is built
fully first, then rendered section by section. Adobe's PDF Print Engine
documentation confirms tiled parallel processing.

### 7.4 Comparison: Parsing and Paint Order

| Aspect | Adobe Acrobat | Chromium / PDFium |
|---|---|---|
| **Architecture** | Retained-mode graphic tree (scene graph) | Immediate-mode flat deque |
| **Intermediate representation** | Tree with leaf and group nodes | `std::deque<CPDF_PageObject>` |
| **Parse → render decoupling** | Yes — tree built first, rendered separately | Minimal — objects in deque, rendered in forward pass |
| **Object reordering** | Yes — GPU batching reorders opaques, Z-depth resolves correctness | Never — strict content stream order |
| **Object batching** | Yes — same-type opaques grouped for GPU instancing | No — each object rendered individually |
| **Transparent object order** | Strict stream order (not batched/reordered) | Strict stream order |
| **Form XObjects** | Parsed into sub-tree, rendered as group node | Parsed into nested deque, rendered inline at `Do` position |
| **Transparency groups** | Tree groups with GPU texture atlas compositing | Offscreen bitmap, composited back at stream position |
| **Annotations** | Painted after page content; `/Annots` array order; widgets last | Painted as separate layer after page content; `/Annots` array order |
| **OCG visibility** | Checked at render time | Checked at render time |
| **q/Q operators** | Push/pop state; no effect on tree structure or paint order | Push/pop state; no effect on deque or paint order |
| **Progressive rendering** | Tree built fully, then rendered in bands/tiles | Stop-object + pausable image rendering |
| **Recursion limit** | Not observable | 64 levels |
| **GDI fallback order** | Sequential tree traversal (no reordering) | N/A — always sequential |

### 7.5 Implications for Emulation

1. **Both engines paint in content-stream order for transparent objects.** The
   reordering in Adobe only applies to opaque, constant-colored shapes on the
   GPU path. For transparency, blend modes, and gradients, both engines are
   strictly sequential.

2. **The display list is the stream.** PDFium's deque is a 1:1 mapping of paint
   operators. Adobe's tree is structurally richer but traverses to the same
   logical order.

3. **Adobe's GPU batching changes pixel-level results for opaques.** Z-buffer
   depth testing resolves overlaps, but anti-aliased edges of batched objects
   may composite differently than they would in strict sequential order. This
   can produce subtle differences in edge pixels between Adobe's GPU path and
   its GDI fallback (or vs PDFium).

4. **Form XObjects are inlined in both.** A `Do` triggers rendering of the
   form's content between whatever came before and after in the parent stream.

5. **Annotations are a separate pass in both.** All page content first, then
   annotations. Widget annotations (form fields) render last in Adobe, giving
   them the highest z-order.

6. **OCG filtering is render-time in both.** The object list/tree contains all
   objects; hidden ones are skipped during rendering.

---


## 8. Emulation Parameters

To emulate each viewer's rendering, the following parameters are needed:

### 8.1 Adobe Acrobat Emulation

```
# Coordinate pipeline
snap_to_device_tolerance: 0.0001
pixel_overlap: 0.01
stroke_adjust: true
text_grid_enabled: true
resolution_model: discrete
coordinate_precision: dual (int16 below threshold, int32 above)

# Text
hinting: full_cff (BlueValues, StemSnap, histogram stem detection)
aa_mode: dynamic_per_glyph
glyph_advance_rounding: round_with_zero_guard

# Thin lines
enhance_thin_lines: true | false  (user preference)
enhance_threshold: 1.0 user_unit  (triggers when width < 1pt)
enhance_effect: clamp_to_1px_black
line_weights_view: true | false  (Ctrl+5 toggle)
stroke_adjust_widening: snap_edges_to_pixel_boundary
device_pixel_size_thresholds:
  convert_all_dashes: <resolution-dependent>
  atc_threshold: <resolution-dependent>
  truetype_threshold: <resolution-dependent>

# Compositing
fill_overlap_prevention: pixel_overlap_0.01
gpu_compositing: dx9_shaders
gdi_fallback: true
knockout_groups: fully_supported (depth_buffer + algebraic)
blend_execution: cpu_integer + dx9_gpu_shaders
```

### 8.2 Chromium/PDFium Emulation

```
# Coordinate pipeline
snap_to_device_tolerance: none
pixel_overlap: none
stroke_adjust: endpoint_snap_only  (point.xy = int(xy) + 0.5)
text_grid_enabled: false
resolution_model: continuous (zoom × device_scale_factor)
coordinate_precision: float32

# Text
hinting: freetype_autohint
aa_mode: fixed_grayscale
glyph_x_rounding: round (normal) | floor (lcd)
glyph_y_rounding: round
glyph_advance_rounding: round_with_drift_compensation

# Thin lines
min_stroke_width_device_px: 1.0  (hard clamp in AGG)
zero_area_thin_alpha_factor: 0.25  (alpha >> 2)
degenerate_segment_nudge: +1px in X
min_dash_cycle_device_px: 0.1
min_dash_segment: 0.1  (replaces segments < 0.000001)

# Rounding
rect_expansion: floor_left_ceil_right (GetOuterRect)
rect_contraction: ceil_left_floor_right (GetInnerRect)
image_dest_size: ceil
image_edge_snapping: snap_axis_aligned_to_pixel_grid
span_preservation: match_float_range

# Compositing
fill_overlap_prevention: none
fill_stroke_overlap: offscreen_knockout_when_semi_transparent
alpha_model: straight (not premultiplied)
alpha_composite: porter_duff_over
knockout_groups: supported (backdrop bitmap)
blend_execution: cpu_integer_only
gpu_compositing: none
gdi_fallback: none
```
