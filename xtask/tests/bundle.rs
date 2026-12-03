//! Full `cargo xtask bundle` for the host: the ad-hoc signed app on macOS, the `.tar.gz` on Linux.
//!
//! Slow (two release builds), so it is ignored by default:
//! `cargo test -p xtask --test bundle -- --ignored`.

// Integration-test helpers sit outside `#[test]` fns, where clippy.toml's allowance does not reach.
#![allow(clippy::expect_used)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use xtask::bundle::target::Arch;
#[cfg(target_os = "linux")]
use xtask::bundle::target::Target;
use xtask::paths;

fn run_ok(cmd: &mut Command) -> String {
    let out = cmd.output().expect("spawn");
    assert!(
        out.status.success(),
        "{cmd:?} failed: {}\n{}",
        String::from_utf8_lossy(&out.stderr),
        String::from_utf8_lossy(&out.stdout)
    );
    format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

fn bundle_dir(root: &Path) -> PathBuf {
    std::env::var_os("CARGO_TARGET_DIR")
        .map_or_else(|| root.join("target"), PathBuf::from)
        .join("bundle")
}

#[cfg(target_os = "macos")]
#[test]
#[ignore = "builds the app and the CLI in release mode; run with --ignored"]
fn host_bundle_is_a_valid_ad_hoc_signed_app() {
    let root = paths::workspace_root().expect("root");
    let version = env!("CARGO_PKG_VERSION");
    let (arch, lipo_arch) = match Arch::host().expect("macOS host") {
        Arch::Aarch64 => ("aarch64", "arm64"),
        Arch::X86_64 => ("x86_64", "x86_64"),
    };

    let mut log = Vec::new();
    xtask::run(["xtask", "bundle"], &mut log).expect("bundle succeeds");
    let log = String::from_utf8(log).expect("utf8 log");
    assert!(log.contains("ad-hoc signed"), "{log}");

    // app layout
    let app = bundle_dir(&root).join("pdfxray.app");
    for rel in [
        "Contents/Info.plist",
        "Contents/PkgInfo",
        "Contents/MacOS/pdfxray-app",
        "Contents/Resources/pdfxray.icns",
        "Contents/Resources/LICENSE",
        "Contents/Resources/THIRD-PARTY.txt",
        "Contents/_CodeSignature/CodeResources",
    ] {
        assert!(app.join(rel).is_file(), "{rel} missing from the app");
    }
    run_ok(
        Command::new("plutil")
            .arg("-lint")
            .arg(app.join("Contents/Info.plist")),
    );
    let plist = fs::read_to_string(app.join("Contents/Info.plist")).expect("plist");
    assert!(plist.contains("<string>dev.pdfxray.app</string>"));
    assert!(plist.contains(&format!("<string>{version}</string>")));
    // PDF is a document type the app views; plutil reads it back as such
    let types = run_ok(
        Command::new("plutil")
            .args(["-extract", "CFBundleDocumentTypes.0.LSItemContentTypes.0", "raw"])
            .arg(app.join("Contents/Info.plist")),
    );
    assert_eq!(types.trim(), "com.adobe.pdf");

    // signature: valid, ad-hoc, hardened runtime
    run_ok(
        Command::new("codesign")
            .args(["--verify", "--strict", "--verbose=2"])
            .arg(&app),
    );
    let details = run_ok(Command::new("codesign").args(["-dv", "--verbose=4"]).arg(&app));
    assert!(details.contains("Signature=adhoc"), "{details}");
    assert!(details.contains("Identifier=dev.pdfxray.app"), "{details}");
    assert!(details.contains("(adhoc,runtime)"), "{details}");

    // the executable is for this machine only
    let archs = run_ok(
        Command::new("lipo")
            .arg("-archs")
            .arg(app.join("Contents/MacOS/pdfxray-app")),
    );
    assert_eq!(archs.trim(), lipo_arch);

    // the zip: unpack it and run the CLI from it
    let release = format!("pdfxray-{version}-macos-{arch}");
    let zip = bundle_dir(&root).join(format!("{release}.zip"));
    assert!(zip.is_file(), "{} missing", zip.display());
    let unpacked = std::env::temp_dir().join(format!("xtask-bundle-test-{}", std::process::id()));
    let _ = fs::remove_dir_all(&unpacked);
    fs::create_dir_all(&unpacked).expect("mkdir");
    run_ok(Command::new("ditto").args(["-x", "-k"]).arg(&zip).arg(&unpacked));

    let top = unpacked.join(&release);
    for name in [
        "pdfxray.app",
        "pdfxray",
        "README.md",
        "LICENSE",
        "THIRD-PARTY.txt",
    ] {
        assert!(top.join(name).exists(), "{name} missing from the zip");
    }
    let third = fs::read_to_string(top.join("THIRD-PARTY.txt")).expect("notice");
    assert!(third.contains("Crates ("), "{third}");
    assert!(third.contains("hayro-syntax"), "no hayro crate in the notice");
    assert!(
        !third.contains("pdfxray-core"),
        "workspace crate leaked into the notice"
    );

    let cli = top.join("pdfxray");
    run_ok(Command::new("codesign").args(["--verify", "--strict"]).arg(&cli));
    run_ok(
        Command::new("codesign")
            .args(["--verify", "--strict"])
            .arg(top.join("pdfxray.app")),
    );
    let cli_details = run_ok(Command::new("codesign").arg("-dv").arg(&cli));
    assert!(
        cli_details.contains("Identifier=dev.pdfxray.cli"),
        "{cli_details}"
    );
    let reported = run_ok(Command::new(&cli).arg("--version"));
    assert!(
        reported.contains(version),
        "`pdfxray --version` printed {reported:?}"
    );

    let _ = fs::remove_dir_all(&unpacked);
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "builds the app and the CLI in release mode; run with --ignored"]
fn host_bundle_is_an_archive_whose_cli_runs() {
    let root = paths::workspace_root().expect("root");
    let version = env!("CARGO_PKG_VERSION");
    let arch = Target::Single(Arch::host().expect("aarch64 or x86_64")).label();

    let mut log = Vec::new();
    xtask::run(["xtask", "bundle"], &mut log).expect("bundle succeeds");
    let log = String::from_utf8(log).expect("utf8 log");
    let release = format!("pdfxray-{version}-linux-{arch}");
    assert!(log.starts_with(&format!("bundling {release}\n")), "{log}");

    // Unpacked by the system's tar, the way a user installs it.
    let archive = bundle_dir(&root).join(format!("{release}.tar.gz"));
    let unpacked = std::env::temp_dir().join(format!("xtask-bundle-test-{}", std::process::id()));
    let _ = fs::remove_dir_all(&unpacked);
    fs::create_dir_all(&unpacked).expect("mkdir");
    let listing = run_ok(Command::new("tar").arg("-tzf").arg(&archive));
    let mut files: Vec<&str> = listing.lines().filter(|l| !l.ends_with('/')).collect();
    files.sort_unstable();
    let expected: Vec<String> = [
        "bin/pdfxray",
        "bin/pdfxray-app",
        "share/applications/pdfxray.desktop",
        "share/doc/pdfxray/LICENSE",
        "share/doc/pdfxray/README.md",
        "share/doc/pdfxray/THIRD-PARTY.txt",
        "share/icons/hicolor/256x256/apps/pdfxray.png",
    ]
    .iter()
    .map(|rel| format!("{release}/{rel}"))
    .collect();
    assert_eq!(files, expected);
    run_ok(
        Command::new("tar")
            .args(["-xzf"])
            .arg(&archive)
            .arg("-C")
            .arg(&unpacked)
            .arg("--strip-components=1"),
    );

    let third = fs::read_to_string(unpacked.join("share/doc/pdfxray/THIRD-PARTY.txt")).expect("notice");
    assert!(third.contains("hayro-syntax"), "no hayro crate in the notice");
    assert!(third.contains("\nFonts (2)\n"), "no font licences in the notice");
    assert!(
        !third.contains("pdfxray-core"),
        "workspace crate leaked into the notice"
    );

    let reported = run_ok(Command::new(unpacked.join("bin/pdfxray")).arg("--version"));
    assert_eq!(reported.trim(), format!("pdfxray {version}"));
    // Smoke: the CLI reads a PDF from the archive.
    let fixture = root.join("fixtures/generated/minimal-one-page.pdf");
    let info = run_ok(
        Command::new(unpacked.join("bin/pdfxray"))
            .arg("info")
            .arg(&fixture),
    );
    assert!(info.contains("\"page_count\":1,"), "{info}");

    let _ = fs::remove_dir_all(&unpacked);
}
