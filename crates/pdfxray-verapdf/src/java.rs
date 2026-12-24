//! Locating and probing a Java runtime. veraPDF needs Java 11 or newer; the runtime is the
//! user's, we never bundle one.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use crate::process::run_captured;

/// Oldest Java major version veraPDF 1.30 runs on.
pub const MIN_JAVA_MAJOR: u32 = 11;

const PROBE_TIMEOUT: Duration = Duration::from_secs(30);

/// A working Java runtime.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JavaRuntime {
    /// The real `java` executable (version-manager shims such as asdf's are resolved through
    /// the `java.home` property the runtime reports about itself).
    pub executable: PathBuf,
    /// `java.version`, e.g. `21.0.13`.
    pub version: String,
    /// Major version, e.g. `21`.
    pub major: u32,
}

/// Finds a usable Java runtime: `explicit`, then `$JAVA_HOME/bin/java`, then `java` on `PATH`,
/// then macOS' `/usr/libexec/java_home`.
#[must_use]
pub fn find_java(explicit: Option<&Path>) -> Option<JavaRuntime> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(path) = explicit {
        candidates.push(path.to_path_buf());
    }
    if let Some(home) = std::env::var_os("JAVA_HOME").filter(|h| !h.is_empty()) {
        candidates.push(Path::new(&home).join("bin").join("java"));
    }
    candidates.push(PathBuf::from("java"));
    if let Some(home) = macos_java_home() {
        candidates.push(home.join("bin").join("java"));
    }
    candidates.into_iter().find_map(|c| probe_java(&c))
}

/// Runs `<candidate> -XshowSettings:properties -version` and accepts it when it is Java
/// [`MIN_JAVA_MAJOR`] or newer.
#[must_use]
pub fn probe_java(candidate: &Path) -> Option<JavaRuntime> {
    let mut cmd = Command::new(candidate);
    cmd.args(["-XshowSettings:properties", "-version"]);
    let out = run_captured(&mut cmd, PROBE_TIMEOUT, None, 64 * 1024, 256 * 1024).ok()?;
    if !out.status.success() {
        return None;
    }
    // The JVM prints settings and the version banner on stderr.
    let text = String::from_utf8_lossy(&out.stderr);
    let version = property(&text, "java.version")?;
    let major = parse_major(&version)?;
    if major < MIN_JAVA_MAJOR {
        return None;
    }
    let executable = property(&text, "java.home")
        .map(|home| Path::new(&home).join("bin").join("java"))
        .filter(|p| p.is_file())
        .unwrap_or_else(|| candidate.to_path_buf());
    Some(JavaRuntime {
        executable,
        version,
        major,
    })
}

fn property(settings: &str, key: &str) -> Option<String> {
    settings.lines().find_map(|line| {
        let (k, v) = line.trim().split_once('=')?;
        (k.trim() == key).then(|| v.trim().to_owned())
    })
}

/// `21.0.13` -> 21, `1.8.0_392` -> 8, `11` -> 11.
fn parse_major(version: &str) -> Option<u32> {
    let mut parts = version.split(['.', '_', '-', '+']);
    let first: u32 = parts.next()?.parse().ok()?;
    if first == 1 {
        parts.next()?.parse().ok()
    } else {
        Some(first)
    }
}

#[cfg(target_os = "macos")]
fn macos_java_home() -> Option<PathBuf> {
    let mut cmd = Command::new("/usr/libexec/java_home");
    let out = run_captured(&mut cmd, Duration::from_secs(10), None, 4096, 4096).ok()?;
    if !out.status.success() {
        return None;
    }
    let home = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    (!home.is_empty()).then(|| PathBuf::from(home))
}

#[cfg(not(target_os = "macos"))]
fn macos_java_home() -> Option<PathBuf> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    #[test]
    fn major_versions() {
        let got: Vec<Option<u32>> = ["21.0.13", "1.8.0_392", "11", "17.0.19+10", "25-ea", "x", ""]
            .iter()
            .map(|v| parse_major(v))
            .collect();
        assert_eq!(
            got,
            vec![Some(21), Some(8), Some(11), Some(17), Some(25), None, None]
        );
    }

    #[test]
    fn reads_properties_from_the_settings_dump() {
        let dump = "Property settings:\n    java.home = /opt/jdk\n    java.version = 21.0.13\n    java.versionx = no\n";
        assert_eq!(
            (
                property(dump, "java.home"),
                property(dump, "java.version"),
                property(dump, "nope")
            ),
            (Some("/opt/jdk".to_owned()), Some("21.0.13".to_owned()), None)
        );
    }

    #[test]
    fn a_missing_candidate_is_rejected() {
        assert_eq!(probe_java(Path::new("/definitely/not/java")), None);
    }

    /// Writes `<dir>/bin/java`: a script that prints the settings dump of a JVM reporting
    /// `version` and `java.home = <dir>` on stderr, as `java -XshowSettings:properties` does, and
    /// exits with `exit`.
    fn fake_java(dir: &Path, version: &str, exit: u8) -> PathBuf {
        let bin = dir.join("bin");
        std::fs::create_dir_all(&bin).expect("mkdir bin");
        let java = bin.join("java");
        let script = format!(
            "#!/bin/sh\nprintf 'Property settings:\\n    java.home = {home}\\n    java.version = {version}\\n\\nopenjdk version \"{version}\"\\n' >&2\nexit {exit}\n",
            home = dir.display()
        );
        // A child `sh` writes the script, so this process never holds a write handle to it: a
        // handle that another test thread's fork inherited would make running it fail with
        // ETXTBSY on Linux.
        let status = std::process::Command::new("sh")
            .args(["-c", "printf '%s' \"$1\" > \"$2\" && chmod 755 \"$2\"", "sh"])
            .arg(&script)
            .arg(&java)
            .status()
            .expect("run sh");
        assert!(status.success(), "writing the fake java failed: {status}");
        java
    }

    #[test]
    fn java_11_is_the_oldest_runtime_accepted() {
        // Two fake runtimes that exit 0: one reports 11.0.2, the other 10.0.2.
        let eleven = crate::scratch::dir("java-11");
        let java = fake_java(&eleven, "11.0.2", 0);
        assert_eq!(
            probe_java(&java),
            Some(JavaRuntime {
                executable: eleven.join("bin").join("java"),
                version: "11.0.2".to_owned(),
                major: 11,
            })
        );
        // Smoke: one major version older is rejected.
        let ten = crate::scratch::dir("java-10");
        assert_eq!(probe_java(&fake_java(&ten, "10.0.2", 0)), None);
    }

    #[test]
    fn a_runtime_whose_probe_fails_is_rejected() {
        // A fake runtime reporting Java 21 in its settings dump, but exiting 1.
        let failing = crate::scratch::dir("java-failing");
        assert_eq!(probe_java(&fake_java(&failing, "21.0.13", 1)), None);
        // Smoke: the same dump with exit 0 is a runtime.
        let working = crate::scratch::dir("java-working");
        assert_eq!(
            probe_java(&fake_java(&working, "21.0.13", 0)),
            Some(JavaRuntime {
                executable: working.join("bin").join("java"),
                version: "21.0.13".to_owned(),
                major: 21,
            })
        );
    }

    /// Set (to the explicit candidate) only in the child process that
    /// `java_home_is_tried_when_nothing_explicit_is_given` starts.
    const CHILD_EXPLICIT: &str = "PDFXRAY_TEST_FIND_JAVA_EXPLICIT";

    /// Runs `find_java` under the environment its parent test set up (the crate forbids `unsafe`,
    /// so `std::env::set_var` is out) and prints both results. A no-op in a normal test run.
    #[test]
    fn find_java_in_the_child_environment() {
        let Some(explicit) = std::env::var_os(CHILD_EXPLICIT) else {
            return;
        };
        println!("find_java(None) = {:?}", find_java(None));
        println!(
            "find_java(Some(explicit)) = {:?}",
            find_java(Some(Path::new(&explicit)))
        );
    }

    #[test]
    fn java_home_is_tried_when_nothing_explicit_is_given() {
        // `$JAVA_HOME` holds a fake Java 17, an explicit candidate is a fake Java 21, and `PATH`
        // is an empty directory, so no other `java` can answer first.
        let dir = crate::scratch::dir("java-home-env");
        let home = dir.join("home");
        let explicit = dir.join("explicit");
        let empty_path = dir.join("empty-path");
        std::fs::create_dir_all(&empty_path).expect("mkdir");
        fake_java(&home, "17.0.19", 0);
        let explicit_java = fake_java(&explicit, "21.0.13", 0);

        let child = Command::new(std::env::current_exe().expect("test binary"))
            .args([
                "--exact",
                "java::tests::find_java_in_the_child_environment",
                "--nocapture",
                "--test-threads=1",
            ])
            .env("JAVA_HOME", &home)
            .env("PATH", &empty_path)
            .env(CHILD_EXPLICIT, &explicit_java)
            .output()
            .expect("run the child");
        let stdout = String::from_utf8_lossy(&child.stdout);
        // libtest prints `test <name> ... ` on the line of the first result.
        let results: Vec<&str> = stdout
            .lines()
            .filter_map(|l| l.find("find_java(").map(|at| &l[at..]))
            .collect();

        let runtime = |root: &Path, version: &str, major: u32| JavaRuntime {
            executable: root.join("bin").join("java"),
            version: version.to_owned(),
            major,
        };
        assert_eq!(
            (child.status.success(), results.first().copied()),
            (
                true,
                Some(format!("find_java(None) = {:?}", Some(runtime(&home, "17.0.19", 17))).as_str())
            ),
            "child output:\n{stdout}"
        );
        // Smoke: an explicit candidate still wins over `$JAVA_HOME`.
        assert_eq!(
            results.get(1).copied(),
            Some(
                format!(
                    "find_java(Some(explicit)) = {:?}",
                    Some(runtime(&explicit, "21.0.13", 21))
                )
                .as_str()
            )
        );
    }
}
