# Changelog

What changed in each release of pdfxray, newest first. The section of a release is also its
notes in the app's update dialog and on its GitHub release, so it is written for the people who
use pdfxray. A release cannot be published without one (see `docs/releasing.md`).

## [Unreleased]

### Changed

- pdfxray's GitHub repository is now github.com/pdfxray/pdfxray: the About panel, Help ›
  pdfxray User Guide and the update dialog's *Version History* button go there, and the agent
  skill installs with `npx skills add pdfxray/pdfxray`. Links to the old address still lead
  there.

## [0.9.2] - 2026-12-24

### Fixed

- On Linux, the menu entry lists pdfxray once, under Development: it named two main
  categories, so some desktops showed it twice.
- An LZW-compressed stream, or an object kept in one, is no longer cut short when its data
  repeats the clear code.
- A free cross-reference entry whose next object number is out of range is reported as
  `xref-entry-malformed` instead of being read as 0 without a word.
- A file whose `startxref` points nowhere and that has no cross-reference section reports
  `startxref-wrong` once, not twice.
- An object stream whose header lists fewer objects than its `/N` says is reported as
  `objstm-malformed`, however small the stream.
- An object whose value is a stray word before `endobj` is no longer also reported as
  `missing-endobj`, and its byte range ends at `endobj`.
- A damaged string or name right after an object's value, in place of a dictionary key, or in
  place of a cross-reference entry is reported once, not twice.
- **Invisible items** no longer marks a spot colour or DeviceN colour at full ink, or an indexed
  colour, as white-on-white.
- Emulating Chrome or Edge, a closed path that runs along a rectangle's edges and back without
  enclosing anything is no longer painted as the whole rectangle.
- Emulating Acrobat on the GPU, a page too tall to draw with Acrobat's extra samples is drawn
  as Acrobat's other path draws it, with smooth edges, instead of with hard ones.
- A font whose `/W` widths run past the largest character code no longer gives widths to the
  wrong codes: the widths that fit are kept and the rest are dropped.
- A Type 3 font without `/FirstChar` and `/LastChar` places its glyphs where the page draws
  them, so the page no longer reports that its text could not be matched.
- A text operator given more than one string, or `"` given extra numbers, reads the last
  string, as the page draws it.
- A font reference whose numbers no file can hold is no longer shown as a different object.
- A tag's text preview that stops exactly where a child element ends now ends in `…`.
- The Inspector no longer shows an empty **Content** group for a tag that has no page, no
  marked content and no text.
- The Inspector shows a stream's negative `/Length` as the file declares it, instead of 0.
- The Inspector shows character code 0 as `0 (0x0)` when the page was read without problems,
  as the glyph details do, instead of "unknown".
- Selecting an operator, or a finding of a validation run, far down its drawer scrolls it into
  view; it stayed below the visible rows.
- A decoded text stream longer than 2,000 lines shows its "… N more lines" note under the list
  again; it was laid out below the card and never shown.
- A font's specimen fitted to the centre card no longer lets the card scroll sideways, and
  shown at 1:1 it keeps the same margin on both sides.
- Comparing two files, switching the page pairs from **By number** back to **Matched** keeps the
  page of A on the canvas, even when B's page is paired earlier.
- The explanation of `trailer-size-inconsistent` no longer names a huge object number, or drops
  the minus sign, when `/Size` is negative, and one byte after `%%EOF` is explained as "1 byte
  follows".

## [0.9.1] - 2026-12-05

### Changed

- **Chrome and Edge emulation, checked against PDFium's own renders.** A rectangle filled
  without an outline now covers whole pixels, as PDFium draws it, so coloured strips and cells
  that meet between two pixels no longer show a lighter seam. Glyphs start on a third of a
  pixel across the page and on a whole pixel down it, as PDFium places them, instead of on
  whole pixels both ways. A cell filled and outlined in one go is still drawn where it falls.

### Fixed

- Emulating Chrome or Edge on a display at 96 DPI or another scale that is not a whole number,
  a rectangular clip or an upright image that sits on whole pixels no longer grows by one
  pixel.

## [0.9.0] - 2026-12-03

### Added

- **Linux.** Each release now has a Linux archive for x86_64 and for aarch64, with the command
  line `pdfxray` and the app `pdfxray-app`, for Linux with glibc 2.35 or newer (Ubuntu 22.04,
  Debian 12, Fedora 36 and later). Unpack it into `~/.local` to install both, with a menu entry
  and "Open With" for PDFs. See "Using pdfxray on Linux" in the user guide.

### Fixed

- On Linux, the zoom keys (Ctrl+=, Ctrl++, Ctrl+-, Ctrl+0, Ctrl+9) and Validate (Ctrl+Shift+V)
  work in the window, and tooltips show Ctrl instead of ⌘. The zoom keys zoom the page, not the
  whole window.
- ⌘+ zooms the page in, like ⌘=.

## [0.8.0] - 2026-11-17

### Added

- **Compare any two files.** Pages can be paired by number (*Matched · By number* on the
  comparison's toolbar) instead of by what they hold, so two files that share nothing are shown
  side by side, overlaid, masked and stepped through in paint order like two versions of one.
  Two files that share no page are compared by number from the start.

### Fixed

- Comparing a small page with a much larger one no longer asks for a picture larger than the GPU
  takes (which stopped the comparison from drawing): the picture is sized for both pages.
- The comparison's toolbar no longer runs its controls into each other in a narrow window:
  *Paint order*, then *End comparison*, fold to their icons.

## [0.7.0] - 2026-11-13

### Added

- **Paint order as each viewer paints.** Emulating Acrobat, form fields are painted after every
  other annotation, as Acrobat does whatever order the page lists them in. With its *2D
  graphics acceleration* (on as Acrobat starts, a switch in the display popover, `--no-gpu` on
  the command line), opaque shapes that meet in the middle of a pixel leave no seam, as on
  Acrobat's GPU path; off, every shape is painted in turn as on its GDI path and in Chrome.

## [0.6.0] - 2026-11-11

### Added

- **Thin lines as each viewer draws them.** Emulating Chrome or Edge, no stroke is under one
  device pixel, a fill without area is a faint 1 px line, a dot of a segment still shows, and
  tiny dash patterns draw solid. Emulating Acrobat, stroke adjustment makes a thin line 1 px or
  2 px depending on where it falls, and its *Enhance thin lines* and *Line weights* preferences
  are switches in the display popover (`--no-enhance-thin-lines`, `--no-line-weights` with
  `pdfxray render --emulate acrobat`).
- **Text is hinted as each viewer hints it**, so small text is as sharp as on that screen:
  Acrobat with the font's own hints, Chrome and Edge with the autohinter.
- While emulating, the canvas zoom moves in whole steps of the emulated pixels (½×, 1×, 2×…),
  so they are never stretched unevenly or smoothed: ⌘0 is 1×, one emulated pixel on one
  display pixel. The wheel and a pinch follow the hand and settle on a step when it stops.

### Changed

- **Paint order steps both files of a comparison.** Each file keeps its own step and its page is
  cut there, so both can be stepped without switching sides. The Paint order tab has a row and a
  track per file, each moving that file alone; the buttons, the arrow keys and play move both,
  or the one the new *Moves* switch (A · Both · B) picks. Moving both, the files turn the page
  together: one at the end of its page waits for the other, forward and back.

## [0.5.0] - 2026-11-11

### Added

- **See a page as a Windows viewer draws it.** The display item in the status bar emulates a
  Windows screen (its size, scaling or DPI, and the viewer's zoom) and the way Chrome, Edge or
  Acrobat round what lands between two pixels: glyph positions, clips, images, thin strokes.
  Zoom in to see each device pixel. Measure's *On screen* counts that screen's pixels.
- `pdfxray render` takes the same: `--emulate chrome|edge|acrobat`, `--dpi`, `--screen` and
  `--zoom` (a percentage, `fit-width` or `fit-page`), and reports them in its JSON.
- **Paint order while comparing.** The comparison's toolbar has Paint order (`P`): it steps one
  side at a time, painting that side's page up to the step and the other whole, side by side,
  overlaid or as a mask. An A | B switch in the Paint order tab picks the side.
- The paint-order track marks where each page starts. **Page start** and **Page end** (`Home`
  and `End`) replace the first and last operator buttons: at the edge of a page they go on to
  the page before or after.
- **Go to paint order** on the selection bar and in right-click menus: the stepper starts at the
  first operator that paints the element.
- An **Unpainted boxes** switch in the Paint order tab hides the outlines of what is not painted
  yet.
- In the Inspector's *Stack at this point*, *+N more* rows list twenty more operators each, and
  *Show fewer* folds them again.
- **Save image…** writes an image of the document to a PNG at its own size, with its
  transparency: from the image's preview card, the Inspector, or the right-click menu of the
  image or of the `Do` that paints it.

### Changed

- The Inspector's page bbox is a row per coordinate, each named for its edge (`x0 · left` …),
  instead of one `[x0 y0 x1 y1]` array.
- With two elements selected, *Between A and B* shows how deep they overlap as well as how far
  apart they are, the gap or overlap along each axis, the shared area, and the size in screen
  pixels, flagging one under a pixel. Small lengths keep four decimals. The tiles that repeated
  the gap in other units are gone; the status bar's unit switch does that.

## [0.4.0] - 2026-11-05

### Added

- **Compare two PDFs.** Open a second version of a file with File › Compare With… (⌥⌘O), by
  dropping it with ⌥ held, or with `pdfxray-app a.pdf --compare b.pdf`. See both side by side,
  overlaid in two inks, or as a mask of what changed. A new Changes list, grouped by page,
  takes you to each change. ⌘R reads the compared file again after you edit it.
- Elements are matched by what they say and where they are, never by object number, so a file
  that was re-saved with every object renumbered still compares cleanly.
- `pdfxray diff a.pdf b.pdf` reports what changed (modified, moved, added, removed) as JSON,
  with `--page`, `--scope all|tags|ink`, `--include-unchanged` and a per-page visual score
  with `--visual`. It exits 0 when nothing changed, 1 when something did and 2 on error.
- **An agent skill** teaches coding agents to inspect PDFs with the `pdfxray` CLI instead of
  guessing: `npx skills add pdfxray/pdfxray`.
- `pdfxray render` draws the View menu's annotations (`--tags`, `--labels`, `--artifacts`,
  `--nesting`, `--reading-order`) and compares a page with another file (`--against`, with
  `--mode side-by-side|overlay|mask`).

### Changed

- **Paint order steps through the whole document**, not only the current page. The slider,
  the arrows and play carry on to the next page, and the tab reads like
  `211 / 1120 ops   page 3 · op #42`.
- **Much less memory.** The page, thumbnail and preview threads now share one copy of the
  document instead of opening their own: a 200-page file takes about 410 MB instead of 1.4 GB.

### Removed

- `pdfxray compare`. Use `pdfxray render <file> <page> --reference pdfium --mode mask`, which
  is what it did.

### Known limits

- An untagged file is compared page by page, by the ink the pages share, not element by element.
- An encrypted file is compared on its structure only.
- Comparing files of more than 300 pages a side is slow and takes a lot of memory. The app
  warns, then compares anyway.

## [0.3.0] - 2026-11-02

### Added

- The Tag roles card lists a table's rows (TR), header cells (TH) and data cells (TD) under
  *Table*, so each can be focused on its own.

### Changed

- **Tag labels work without the tag boxes**, and the boxes without the labels. Labels now
  start off: ⇧T shows the boxes, L the labels.

### Fixed

- A long value that wraps in the inspector, such as a page bbox in a narrow panel, no longer
  has the next row drawn over its second line.

## [0.2.0] - 2026-11-02

### Added

- **Select several elements at once**: drag a marquee on empty space or ⌘-drag, ⇧ adds,
  ⌥ subtracts, ⌘A selects all. An action bar and an inspector summary act on them all, and
  `[` and `]` step through them.
- Table header chips show which way each header reads (row, column or both), whether that was
  declared or inferred, and when the two conflict. Hovering or selecting a header shades the
  cells it heads.
- The Tag roles card focuses roles: click a role to show it alone, click again to show all,
  ⇧-click to add or remove one.
- Inspector rows can be reached with Tab and copied with ⌘C (⇧⌘C copies the key too). Long
  arrays wrap and fold.
- Objects get preview cards: images, fonts and colours.
- Space-drag pans the canvas.

### Changed

- ⌘-scroll zooms toward the pointer without scrolling the page.
- Scrolling no longer changes the paint-order step. *Follow step*, on by default, scrolls
  what each step paints into view.
- Validation moved to the side rail, after Revisions. The Validate button in the title bar is
  gone.
- Keyboard focus is visible on every control, and error messages say what to do next.

### Fixed

- The navigator, inspector and drawer lists no longer bounce past their end, which showed
  empty space after a fast scroll.

## [0.1.0] - 2026-10-31

The first release, for Apple Silicon Macs.

- Every layer of a PDF, linked: raw objects and revisions, the page tree and boxes, content
  operators and glyphs, marked content and artifacts, the structure tree and resources.
- A click-to-inspect canvas with a hit stack, rulers, a measure tool and page-box overlays.
- Debug views: X-ray outlines, invisible content, isolate and hide, an operator-by-operator
  paint stepper, clip and transparency views.
- Tags, reading order and what a screen reader announces, with table headers.
- Diagnostics from the syntax layer up, and validation with veraPDF (PDF/UA, WCAG 2.2, PDF/A),
  each finding mapped to the node it concerns.
- The `pdfxray` command line, with the same queries as JSON.
