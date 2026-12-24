//! `bundle` on Linux: the CLI and the app in one `.tar.gz`, laid out as an install prefix.
//!
//! ```text
//! pdfxray-<version>-linux-<arch>/
//!   bin/pdfxray                                   the CLI
//!   bin/pdfxray-app                               the app
//!   share/applications/pdfxray.desktop            menu entry and "Open With" for PDFs
//!   share/icons/hicolor/256x256/apps/pdfxray.png  the icon the entry names
//!   share/doc/pdfxray/{README.md,LICENSE,THIRD-PARTY.txt}
//! ```
//!
//! `tar -xzf <archive> -C ~/.local --strip-components=1` installs it for the current user.
//!
//! The archive is reproducible: entries are sorted, owned by root, with fixed modes and the
//! modification time of `SOURCE_DATE_EPOCH` (the time of the build without it).

use std::ffi::OsString;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail};
use flate2::Compression;
use flate2::write::GzEncoder;

use super::build::{self, APP, CLI};
use super::layout::{self, THIRD_PARTY_FILE};
use super::target::{Arch, Os, Target};
use super::{metadata, resolve_version, thirdparty};
use crate::cli::BundleArgs;
use crate::hash::sha256_file;
use crate::paths;

/// Mode of the executables and the directories.
const EXECUTABLE: u32 = 0o755;
/// Mode of the other files.
const FILE: u32 = 0o644;

/// One file of the archive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Member {
    /// Where its bytes are read from.
    pub source: PathBuf,
    /// Its path below the archive's top folder.
    pub path: String,
    /// True for the binaries.
    pub executable: bool,
}

/// Runs `cargo xtask bundle` on a Linux host.
pub fn bundle(root: &Path, args: &BundleArgs, out: &mut dyn Write) -> Result<()> {
    refuse_macos_options(args)?;
    let target = Target::Single(Arch::host()?);
    let version = resolve_version(args.version.as_deref(), env!("CARGO_PKG_VERSION"))?;
    let release = layout::release_name(&version, Os::Linux, target);
    writeln!(out, "bundling {release}")?;

    let documents = metadata(root, Os::Linux, target)?;
    let target_dir = documents[0].target_directory.clone();
    let bundle_dir = paths::bundle_dir(&target_dir);
    let bin_dir = bundle_dir.join("bin");
    fs::create_dir_all(&bundle_dir).with_context(|| format!("cannot create {}", bundle_dir.display()))?;

    writeln!(out, "building the app and the CLI in release mode")?;
    let app_exe = build::build(&target_dir, &bin_dir, APP, Os::Linux, target)?;
    let cli_exe = build::build(&target_dir, &bin_dir, CLI, Os::Linux, target)?;

    let third_party = bundle_dir.join(THIRD_PARTY_FILE);
    let entries = thirdparty::collect(&documents)?;
    let fonts = thirdparty::fonts(&paths::fonts_dir(root))?;
    fs::write(&third_party, thirdparty::render(&entries, &fonts))
        .with_context(|| format!("cannot write {}", third_party.display()))?;
    writeln!(
        out,
        "third-party notice: {} crates, {} fonts",
        entries.len(),
        fonts.len()
    )?;

    let archive = bundle_dir.join(format!("{release}.tar.gz"));
    let files = members(root, &cli_exe, &app_exe, &third_party);
    write_archive(&archive, &release, &files, source_date_epoch()?)?;
    let (digest, size) = sha256_file(&archive)?;
    writeln!(out, "archive: {} ({size} bytes)", archive.display())?;
    writeln!(out, "sha256: {digest}")?;
    Ok(())
}

/// The options that only mean something for the macOS bundle are an error here, not ignored.
fn refuse_macos_options(args: &BundleArgs) -> Result<()> {
    let given: Vec<&str> = [
        (args.target.is_some(), "--target"),
        (args.sign.is_some(), "--sign"),
        (args.notarize, "--notarize"),
        (args.keychain_profile.is_some(), "--keychain-profile"),
        (args.dmg, "--dmg"),
    ]
    .into_iter()
    .filter_map(|(on, name)| on.then_some(name))
    .collect();
    if !given.is_empty() {
        bail!(
            "{} only apply to the macOS bundle; on Linux `bundle` builds for this machine's architecture",
            given.join(", ")
        );
    }
    Ok(())
}

/// The files of the archive, in the layout of the module documentation.
pub fn members(root: &Path, cli: &Path, app: &Path, third_party: &Path) -> Vec<Member> {
    let member = |source: &Path, path: &str, executable: bool| Member {
        source: source.to_path_buf(),
        path: path.to_owned(),
        executable,
    };
    vec![
        member(cli, "bin/pdfxray", true),
        member(app, "bin/pdfxray-app", true),
        member(
            &root.join("packaging/linux/pdfxray.desktop"),
            "share/applications/pdfxray.desktop",
            false,
        ),
        member(
            &paths::icon_assets_dir(root).join("window-icon-256.png"),
            "share/icons/hicolor/256x256/apps/pdfxray.png",
            false,
        ),
        member(&root.join("README.md"), "share/doc/pdfxray/README.md", false),
        member(&root.join("LICENSE"), "share/doc/pdfxray/LICENSE", false),
        member(third_party, "share/doc/pdfxray/THIRD-PARTY.txt", false),
    ]
}

/// `SOURCE_DATE_EPOCH` when set (reproducible builds), else now.
fn source_date_epoch() -> Result<u64> {
    epoch_from(std::env::var_os("SOURCE_DATE_EPOCH"), || {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or_default()
    })
}

/// The archive's date from the value of `SOURCE_DATE_EPOCH`, `now` when it is unset. A value that
/// is not a number of seconds is an error, not "now": the archive would silently differ.
fn epoch_from(value: Option<OsString>, now: impl FnOnce() -> u64) -> Result<u64> {
    let Some(value) = value else {
        return Ok(now());
    };
    let text = value.to_str().with_context(|| {
        format!(
            "SOURCE_DATE_EPOCH is not a number of seconds: \"{}\"",
            value.display()
        )
    })?;
    text.trim()
        .parse()
        .with_context(|| format!("SOURCE_DATE_EPOCH is not a number of seconds: {text:?}"))
}

/// Writes `files` into the gzip-compressed tar `archive`, below the folder `top`, with every
/// directory on the way: sorted, owned by root, dated `mtime`. Every file is read before the
/// archive is created, so a missing one leaves no half-written archive behind.
pub fn write_archive(archive: &Path, top: &str, files: &[Member], mtime: u64) -> Result<()> {
    let mut dirs: Vec<String> = vec![top.to_owned()];
    for file in files {
        let mut parent = Path::new(&file.path).parent();
        while let Some(dir) = parent.filter(|d| !d.as_os_str().is_empty()) {
            dirs.push(format!("{top}/{}", dir.display()));
            parent = dir.parent();
        }
    }
    dirs.sort();
    dirs.dedup();
    let mut sorted: Vec<&Member> = files.iter().collect();
    sorted.sort_by(|a, b| a.path.cmp(&b.path));
    let contents = sorted
        .iter()
        .map(|member| {
            fs::read(&member.source).with_context(|| format!("cannot read {}", member.source.display()))
        })
        .collect::<Result<Vec<_>>>()?;

    let file = fs::File::create(archive).with_context(|| format!("cannot create {}", archive.display()))?;
    let mut tar = tar::Builder::new(GzEncoder::new(file, Compression::best()));
    for dir in &dirs {
        let mut header = header(tar::EntryType::Directory, EXECUTABLE, 0, mtime);
        tar.append_data(&mut header, format!("{dir}/"), io::empty())
            .with_context(|| format!("cannot add {dir} to {}", archive.display()))?;
    }
    for (member, bytes) in sorted.into_iter().zip(contents) {
        let mode = if member.executable { EXECUTABLE } else { FILE };
        let mut header = header(tar::EntryType::Regular, mode, bytes.len() as u64, mtime);
        let path = format!("{top}/{}", member.path);
        tar.append_data(&mut header, &path, bytes.as_slice())
            .with_context(|| format!("cannot add {path} to {}", archive.display()))?;
    }
    tar.into_inner()
        .and_then(GzEncoder::finish)
        .with_context(|| format!("cannot finish {}", archive.display()))?;
    Ok(())
}

fn header(kind: tar::EntryType, mode: u32, size: u64, mtime: u64) -> tar::Header {
    let mut header = tar::Header::new_gnu();
    header.set_entry_type(kind);
    header.set_mode(mode);
    header.set_size(size);
    header.set_mtime(mtime);
    header.set_uid(0);
    header.set_gid(0);
    header
}

#[cfg(test)]
mod tests {
    use std::io::Read;

    use flate2::read::GzDecoder;

    use super::*;
    use crate::test_util::TempDir;

    /// One archive entry: path, kind, mode, mtime, owner `(uid, gid)` and contents.
    type Archived = (String, char, u32, u64, (u64, u64), String);

    /// Every entry of `archive`.
    fn read_back(archive: &Path) -> Vec<Archived> {
        let file = fs::File::open(archive).expect("open");
        let mut tar = tar::Archive::new(GzDecoder::new(file));
        tar.entries()
            .expect("entries")
            .map(|entry| {
                let mut entry = entry.expect("entry");
                let header = entry.header().clone();
                let mut text = String::new();
                entry.read_to_string(&mut text).expect("read");
                let kind = if header.entry_type().is_dir() { 'd' } else { 'f' };
                (
                    entry.path().expect("path").display().to_string(),
                    kind,
                    header.mode().expect("mode"),
                    header.mtime().expect("mtime"),
                    (header.uid().expect("uid"), header.gid().expect("gid")),
                    text,
                )
            })
            .collect()
    }

    #[test]
    fn the_archive_is_an_install_prefix_below_one_folder() {
        let tmp = TempDir::new("linux-archive");
        let root = tmp.path().join("ws");
        for (rel, text) in [
            ("packaging/linux/pdfxray.desktop", "[Desktop Entry]"),
            ("assets/icon/window-icon-256.png", "png"),
            ("README.md", "readme"),
            ("LICENSE", "mit"),
        ] {
            tmp.write(&format!("ws/{rel}"), text.as_bytes());
        }
        let cli = tmp.write("bin/pdfxray", b"cli");
        let app = tmp.write("bin/pdfxray-app", b"app");
        let notice = tmp.write("THIRD-PARTY.txt", b"notice");
        let archive = tmp.path().join("out.tar.gz");

        let top = "pdfxray-1.2.3-linux-x86_64";
        write_archive(&archive, top, &members(&root, &cli, &app, &notice), 1_700_000_000).expect("write");

        // Every entry belongs to root:root (uid 0, gid 0), whoever built the archive.
        let entry = |path: &str, kind, mode, text: &str| {
            (
                format!("{top}/{path}"),
                kind,
                mode,
                1_700_000_000,
                (0, 0),
                text.to_owned(),
            )
        };
        assert_eq!(
            read_back(&archive),
            [
                (
                    format!("{top}/"),
                    'd',
                    0o755,
                    1_700_000_000,
                    (0, 0),
                    String::new()
                ),
                entry("bin/", 'd', 0o755, ""),
                entry("share/", 'd', 0o755, ""),
                entry("share/applications/", 'd', 0o755, ""),
                entry("share/doc/", 'd', 0o755, ""),
                entry("share/doc/pdfxray/", 'd', 0o755, ""),
                entry("share/icons/", 'd', 0o755, ""),
                entry("share/icons/hicolor/", 'd', 0o755, ""),
                entry("share/icons/hicolor/256x256/", 'd', 0o755, ""),
                entry("share/icons/hicolor/256x256/apps/", 'd', 0o755, ""),
                entry("bin/pdfxray", 'f', 0o755, "cli"),
                entry("bin/pdfxray-app", 'f', 0o755, "app"),
                entry(
                    "share/applications/pdfxray.desktop",
                    'f',
                    0o644,
                    "[Desktop Entry]"
                ),
                entry("share/doc/pdfxray/LICENSE", 'f', 0o644, "mit"),
                entry("share/doc/pdfxray/README.md", 'f', 0o644, "readme"),
                entry("share/doc/pdfxray/THIRD-PARTY.txt", 'f', 0o644, "notice"),
                entry("share/icons/hicolor/256x256/apps/pdfxray.png", 'f', 0o644, "png"),
            ]
        );

        // Smoke: the same inputs give the same bytes (reproducible).
        let again = tmp.path().join("again.tar.gz");
        write_archive(&again, top, &members(&root, &cli, &app, &notice), 1_700_000_000).expect("again");
        assert_eq!(fs::read(&archive).expect("a"), fs::read(&again).expect("b"));
    }

    #[test]
    fn a_missing_source_names_the_file() {
        let tmp = TempDir::new("linux-missing");
        let missing = tmp.path().join("nope");
        let files = [Member {
            source: missing.clone(),
            path: "bin/pdfxray".to_owned(),
            executable: true,
        }];
        let archive = tmp.path().join("x.tar.gz");
        let err = write_archive(&archive, "top", &files, 0).expect_err("missing");
        assert_eq!(err.to_string(), format!("cannot read {}", missing.display()));
        // Smoke: nothing half-written is left where the archive would be.
        assert!(!archive.exists(), "a partial archive was left behind");
    }

    #[test]
    fn the_date_is_source_date_epoch_when_set_and_now_otherwise() {
        let now = || 99;
        assert_eq!(
            epoch_from(Some("1700000000".into()), now).expect("set"),
            1_700_000_000
        );
        assert_eq!(epoch_from(Some(" 42\n".into()), now).expect("trimmed"), 42);
        assert_eq!(epoch_from(None, now).expect("unset"), 99);
        let err = epoch_from(Some("soon".into()), now).expect_err("not a number");
        assert_eq!(
            err.to_string(),
            "SOURCE_DATE_EPOCH is not a number of seconds: \"soon\""
        );
        // Smoke: a value that is not text is refused too, not taken as "now".
        let bytes = std::os::unix::ffi::OsStringExt::from_vec(vec![0xff, b'1']);
        assert!(epoch_from(Some(bytes), now).is_err());
    }

    #[test]
    fn macos_options_are_refused_by_name() {
        let args = BundleArgs {
            target: None,
            version: Some("1.0.0".to_owned()),
            sign: Some("Developer ID".to_owned()),
            notarize: true,
            keychain_profile: None,
            dmg: true,
        };
        let err = refuse_macos_options(&args).expect_err("macOS options");
        assert_eq!(
            err.to_string(),
            "--sign, --notarize, --dmg only apply to the macOS bundle; on Linux `bundle` builds for \
             this machine's architecture"
        );
        // Smoke: `--version` alone is fine.
        let plain = BundleArgs {
            sign: None,
            notarize: false,
            dmg: false,
            ..args
        };
        refuse_macos_options(&plain).expect("version only");
    }
}
