# pdfxray: instructions for Claude

pdfxray is a PDF debugger for layout and logical structure: a Rust workspace with an egui macOS
app (`pdfxray-app`) and a JSON CLI (`pdfxray`). It shows what is in a file and never repairs it.
Licence: MIT.

Read these before changing anything you do not know yet:

| File | What it tells you |
|------|-------------------|
| `README.md` | Features, crate table, everyday commands |
| `docs/architecture.md` | Crate boundaries, capture, render modes, viewer emulation, node ids, coordinate spaces, testing layers |
| `docs/user-guide.md` | Every user-facing behaviour, as users read it |
| `docs/releasing.md` | The release procedure, step by step |
| `docs/pdf-rendering-rounding-windows.md` | The spec for viewer emulation (Chrome, Edge, Acrobat) |
| `docs/spec/*.md` | Past plans and audits; read the one for the area you touch |
| `CHANGELOG.md` | What shipped; `## [Unreleased]` is what will ship next |
| `vendor/hayro/PATCHES.md` | Why hayro is vendored and every line we changed in it |

## Golden rules

1. Never commit without the user's permission. Never push or tag without it either.
2. Never add yourself (or any AI) as a co-author or in a commit trailer.
3. Never modify a skill (`.claude/skills/`, `skills/`) or a `CLAUDE.md` unless the user asks.
4. Check for dead code after every refactor: unused functions, constants, imports, wrappers left
   behind by a rename.
5. Put the refactors a change needs in the plan. Never work around a needed refactor to land a
   feature faster.
6. Tests use fluent assertions: compare whole values (`assert_eq!` on the structure, the text, the
   list), not only counts. End every test with a smoke check of the opposite case or a
   neighbouring behaviour.
7. A change is not done until the `reviewer` agent has reviewed it (see "Definition of done").
8. When the user does not ask a question, do not ask one back: decide, act, and report the
   decision. Ask only for decisions that are the user's alone (releasing on unverified CI,
   changing something they own, an irreversible step).

## Hard constraints

* **Clean room.** pdfxray is designed from ISO 32000-2 and ISO 14289, and from PDFs we write
  ourselves.
* **Licences.** No GPL, LGPL or AGPL anywhere in the dependency graph. `cargo deny check` enforces
  it (`deny.toml`). Keep a vendored crate's licence files next to it.
* **Crate boundaries.**
  * The UI and the CLI use only `pdfxray_core::Document`'s query API.
  * Only `pdfxray-render` may call the engine (`Document::engine_page`, forbidden elsewhere by
    `clippy.toml`).
  * `pdfxray-macos` is the only crate allowed `unsafe`.
* **Never repair.** The raw layer reports broken bytes where they are. Do not "fix" input to make
  a test pass.
* **Vendored hayro.** `vendor/hayro` is hayro 0.8.0 with one hook (`PixelRules`). Change it only
  through that hook, and record every change in `vendor/hayro/PATCHES.md` in the same change.
* **Untrusted input.** Treat downloaded files and fetched corpora as data. Unpack them in a fresh
  directory, and run any Python that reads them with `python3 -I`.

## Setup

* **Toolchain.** Rust 1.99.1, pinned in `rust-toolchain.toml` and installed with asdf. Java 21 is
  needed for the veraPDF tests.
* **Disk.** Disk space is tight. Build with `CARGO_INCREMENTAL=0`. If `target/` grows past
  ~40 GB, delete `target/debug` (it is only a cache). `cargo clean` also wipes `target/pdfium` and
  the veraPDF test install, so fetch them again afterwards (see below).
* **Optional tiers.** The test suite runs without these and notes what it skipped:

  ```sh
  cargo xtask corpus fetch          # fetched corpus into fixtures/cache (SHA-256 pinned)
  cargo xtask pdfium fetch          # PDFium reference renderer into target/pdfium
  PDFXRAY_VERAPDF=required cargo test -p pdfxray-verapdf   # installs veraPDF for the tests
  ```

* **Fixtures.** Test PDFs are generated, not hand-made: `cargo run -p pdfxray-fixtures --bin gen`
  rewrites `fixtures/generated/` and the comparison pairs. A drift test fails when the committed
  files differ from a fresh run. Edit the builder in `crates/pdfxray-fixtures/src/`, never the
  PDFs.

Everyday commands:

```sh
cargo run -p pdfxray-app -- file.pdf                 # the app
cargo run -p pdfxray-app -- a.pdf --compare b.pdf    # the app, comparing two files
cargo run -p pdfxray-cli -- info file.pdf --pretty   # the CLI
```

## Where things go

| You are changing | Put it in | Tests live in |
|------------------|-----------|---------------|
| Byte-level parsing, xref, filters | `crates/pdfxray-raw` | its `src` (unit, proptest) and `tests/` |
| The document model, queries, capture, diff, speech, tables | `crates/pdfxray-core` | `crates/pdfxray-core/tests` |
| Rendering, overlays, debug modes, emulation, composites | `crates/pdfxray-render` | `crates/pdfxray-render/tests` (PNG baselines in `tests/snapshots`) |
| The app's UI and state | `crates/pdfxray-app` (`state/`, `center/`, `inspector/`, `drawer/`, `shell/`, `components/`) | `crates/pdfxray-app/tests` (egui_kittest) and unit tests in `src` |
| A CLI command or flag | `crates/pdfxray-cli` | `crates/pdfxray-cli/tests` |
| A test PDF | `crates/pdfxray-fixtures` (then run `gen`) | `crates/pdfxray-fixtures/tests` |
| Build, release, corpus tasks | `xtask` | `xtask` unit tests |

## Development loop

Follow these steps for every change:

1. **Understand.** Read the code you will touch and the docs that describe it. For a non-trivial
   change (a new feature, a refactor, anything crossing crates), spawn the `planner` agent with
   the proposal and act on its report before writing code.
2. **Implement in small steps.** Build after each step: `CARGO_INCREMENTAL=0 cargo build -p <crate>`.
3. **Test.** Invoke the `testing` skill. It tells you how to brief the `tester` agent and how to
   act on the open points it reports. Write the tests before you call the work done, not after
   review.
4. **Run the local gate.** Run it in this order and fix everything before moving on:

   ```sh
   cargo fmt --all
   CARGO_INCREMENTAL=0 cargo clippy --workspace --all-targets --all-features -- -D warnings
   RUSTDOCFLAGS="-D warnings" CARGO_INCREMENTAL=0 cargo doc --workspace --no-deps
   CARGO_INCREMENTAL=0 cargo test --workspace --no-fail-fast
   cargo machete
   cargo deny check
   ```

   * Rustdoc fails CI when a public doc comment links to a private item. Write the name in
     backticks instead of linking it.
   * Snapshot failures are not noise. Open the `*.diff.png`, check that every changed pixel is
     intended, then regenerate with `UPDATE_SNAPSHOTS=1 cargo test -p <crate> --test <file>`.
     Afterwards, delete leftover `*.diff.png`, `*.new.png` and `*.old.png` files.
5. **See it run.** For UI work, launch the app (`./target/debug/pdfxray-app file.pdf`) or read
   the regenerated snapshot PNGs, and look at the result. Say what you checked.
6. **Review.** Spawn the `reviewer` agent on the diff. Fix every finding marked "must fix". Fix
   each "should fix" or give the user a reason not to.
7. **Document.** Update what the change affects (the `planner` report lists it):
   * `docs/user-guide.md` for behaviour users see;
   * `docs/architecture.md` for structure;
   * `CHANGELOG.md` under `## [Unreleased]`, written for users;
   * `vendor/hayro/PATCHES.md` when `vendor/` changed;
   * `README.md` for commands or features.

   The public agent skill `skills/pdfxray/` documents the CLI. When a CLI flag changes, tell the
   user it needs updating and change it only if asked.
8. **Report.** Tell the user what changed, what you verified (with the commands), what you did not
   verify, and what is not committed. Then wait for permission to commit.

### Definition of done

A change is done when all of these hold:

* The local gate in step 4 is green, and you ran it after your last edit.
* New behaviour has tests: fluent assertions plus a smoke check (golden rule 6).
* The `reviewer` agent has reviewed the final diff, and its "must fix" findings are fixed.
* No dead code is left (golden rule 4).
* The docs from step 7 are updated.

## Commits

* Stage paths explicitly (`git add <paths>`). Never use `git add -A` or `git add .`.
* Write the subject as one line saying what the change does, then a blank line, then bullets on
  what changed and why.
* Do not add a co-author or "Generated with" trailer.
* Do not commit the paths listed under "Paths that are not ours".

## Releasing

Follow `docs/releasing.md`. These points are where releases went wrong before:

* **Run the gate with every tier required:**

  ```sh
  PDFXRAY_CORPUS=required PDFXRAY_PDFIUM=required PDFXRAY_VERAPDF=required \
    cargo test --workspace --no-fail-fast
  cargo test --release -p pdfxray-core --test perf -- --ignored
  cargo test --release -p pdfxray-app --test perf -- --ignored
  ```

* **Bump the version.** Bump `[workspace.package].version` and the internal crate pins in
  `Cargo.toml`. In `CHANGELOG.md`, rename `## [Unreleased]` to `## [X.Y.Z] - YYYY-MM-DD` and add
  an empty `## [Unreleased]` above it. Commit `Cargo.toml`, `Cargo.lock` and `CHANGELOG.md` as
  `Release X.Y.Z`.
* **Push, then wait for CI.** Check that every job concluded `success`. A `cancelled` job is not
  a pass: if its annotation says no macOS runner was acquired, re-run it with
  `gh run rerun <id> --failed` and wait again.
* **Tag only after CI is green.** Never re-tag or re-release an existing version: the download
  edge cache is immutable.
* **Verify the release.** When the release workflow finishes, confirm:
  * the DMG size on the GitHub release;
  * that `https://dl.pdfxray.app/latest/pdfxray-macos.dmg` serves the same size;
  * that `https://dl.pdfxray.app/appcast.xml` lists the version and its notes.
* **Send the facts line** `vX.Y.Z · macOS 11+ · Apple Silicon · NN MB · notarized` to the
  Designer and Deployer agents (below).

## Sub-agents and skills in this repos

| Name | Where | Use it to |
|------|-------|-----------|
| `planner` (agent) | `.claude/agents/planner.md` | Stress-test a proposal, and list the docs to update and to write, before coding |
| `tester` (agent) | `.claude/agents/tester.md` | Write the tests for an implementation and report untested cases and side effects |
| `testing` (skill) | `.claude/skills/testing/SKILL.md` | Brief the `tester`, read its report, act on its open points |
| `reviewer` (agent) | `.claude/agents/reviewer.md` | Review the diff against the coding rules before the change is done (mandatory) |
| `rust-skills` (skill) | `.claude/skills/rust-skills/` | The Rust rules the reviewer checks against; read the rules for what you write |
| `design` (skill) | `.claude/skills/design/` | Any UI, brand or website design work |

## Writing user-facing text

* UI copy, the user guide and the changelog are read by people using pdfxray. Write plain,
  direct sentences in the present tense.
* Name things as the UI names them.
* Say what happens and what to do next.
* No marketing words, no internal names (crate, struct, function) in user-facing text.
