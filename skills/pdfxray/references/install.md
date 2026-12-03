# Installing pdfxray

Install only when `command -v pdfxray` finds nothing, and ask the user first.

Prebuilt downloads exist for:

| System | Requirement | Download |
|---|---|---|
| macOS | Apple Silicon, macOS 11 or later | the app (DMG), which carries the CLI |
| Linux | x86_64 or aarch64, glibc 2.35 or later (Ubuntu 22.04, Debian 12, Fedora 36 or newer) | an archive with the CLI and the app |

There is no Intel Mac or Windows build. Check the system first:

```sh
uname -sm                                    # Darwin arm64 · Linux x86_64 · Linux aarch64
ldd --version | head -1                      # Linux: the glibc version, 2.35 or later
```

On anything else, build from source (section 4) or tell the user there is no build for it.

## 1. macOS: the app, which carries the CLI (recommended)

The DMG is notarized and the app updates itself, and the CLI inside it with it.

1. Download `https://dl.pdfxray.app/latest/pdfxray-macos.dmg` and drag `pdfxray.app` into
   `/Applications`. From a terminal:

   ```sh
   curl -L -o /tmp/pdfxray.dmg https://dl.pdfxray.app/latest/pdfxray-macos.dmg
   hdiutil attach /tmp/pdfxray.dmg -nobrowse -mountpoint /tmp/pdfxray-dmg
   cp -R /tmp/pdfxray-dmg/pdfxray.app /Applications/
   hdiutil detach /tmp/pdfxray-dmg
   ```

2. Put the CLI on the `PATH`:

   ```sh
   ln -s /Applications/pdfxray.app/Contents/MacOS/pdfxray /usr/local/bin/pdfxray
   ```

   If `/usr/local/bin` does not exist or is not writable, this needs `sudo` (ask the user), or
   link into another directory on the `PATH`, such as `~/.local/bin`.

## 2. macOS: the CLI alone

Every release on `https://github.com/matheusAle/pdfxray/releases` has
`pdfxray-<version>-macos-aarch64.zip`. Inside, `pdfxray-<version>-macos-aarch64/pdfxray` is the
bare command-line binary, next to `pdfxray.app`, `README.md`, `LICENSE` and `THIRD-PARTY.txt`.
The same zip is at `https://dl.pdfxray.app/releases/<version>/pdfxray-<version>-macos-aarch64.zip`.
Copy `pdfxray` into a directory on the `PATH`. It does not update itself.

## 3. Linux: the archive (CLI and app)

The newest release's archive is at `https://dl.pdfxray.app/latest/pdfxray-linux-<arch>.tar.gz`,
where `<arch>` is what `uname -m` prints (`x86_64` or `aarch64`). Every release's archive is also
on GitHub as `pdfxray-<version>-linux-<arch>.tar.gz`, next to a `SHA256SUMS`. The archive is an
install prefix:

```text
pdfxray-<version>-linux-<arch>/
  bin/pdfxray            the CLI
  bin/pdfxray-app        the desktop app
  share/applications/pdfxray.desktop, share/icons/…, share/doc/pdfxray/…
```

Install it for the current user, without `sudo`:

```sh
arch="$(uname -m)"
curl -fL -o /tmp/pdfxray.tar.gz "https://dl.pdfxray.app/latest/pdfxray-linux-$arch.tar.gz"
mkdir -p ~/.local
tar -xzf /tmp/pdfxray.tar.gz -C ~/.local --strip-components=1
command -v update-desktop-database >/dev/null && update-desktop-database ~/.local/share/applications
```

This puts `pdfxray` and `pdfxray-app` in `~/.local/bin`, which must be on the `PATH` (it is on
most distributions; otherwise `export PATH="$HOME/.local/bin:$PATH"`, and tell the user). The
menu entry and the icon make the app show up in the desktop's application menu and under "Open
With" for PDFs. Only the CLI is needed? Extract just it:

```sh
mkdir -p ~/.local/bin
tar -xzf /tmp/pdfxray.tar.gz -C ~/.local/bin --strip-components=2 --wildcards '*/bin/pdfxray'
```

To check a download against the release's checksums, fetch the versioned file from GitHub and
run `sha256sum -c --ignore-missing SHA256SUMS` next to it.

Nothing on Linux updates itself: to update, install the newest archive the same way, over the
old one. The app needs an X11 or Wayland desktop; the CLI needs neither and runs on servers and
in containers with glibc 2.35 or later (not on musl systems such as Alpine).

## 4. From source

With Rust (the repository pins its toolchain in `rust-toolchain.toml`):

```sh
cargo install --locked --git https://github.com/matheusAle/pdfxray pdfxray-cli
```

This builds the `pdfxray` binary from the latest source on `main` and puts it in
`~/.cargo/bin`. CI checks it on Apple Silicon macOS and on Linux x86_64.

## Optional extras

* **veraPDF**, for `validate`: needs Java 11 or later. `pdfxray validate --install` downloads the
  pinned veraPDF release when none is found.
* **PDFium**, for `render --reference pdfium` only: a PDFium library found through `--pdfium
  <file or dir>`, the `PDFXRAY_PDFIUM` variable, or the pdfxray data directory
  (`~/Library/Application Support/pdfxray` on macOS, `~/.local/share/pdfxray` on Linux). Without
  it, compare against another file (`--against`) instead.

## Check

```sh
pdfxray --version
pdfxray info some.pdf --pretty
```
