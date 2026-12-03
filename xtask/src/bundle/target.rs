//! Which operating system and CPU architectures a bundle is built for.

use anyhow::{Result, bail};
use clap::ValueEnum;

/// The operating system a bundle is for: always the one running xtask (no cross-OS builds).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Os {
    /// macOS: the signed `.app`, the zip and the disk image.
    MacOs,
    /// Linux (glibc): the CLI and the app in a `.tar.gz`.
    Linux,
}

impl Os {
    /// The operating system running xtask.
    pub fn host() -> Result<Self> {
        Self::from_const(std::env::consts::OS)
    }

    fn from_const(os: &str) -> Result<Self> {
        match os {
            "macos" => Ok(Self::MacOs),
            "linux" => Ok(Self::Linux),
            _ => bail!("`bundle` runs on macOS or Linux (this host is {os})"),
        }
    }

    /// The `<os>` part of the release name.
    pub const fn label(self) -> &'static str {
        match self {
            Self::MacOs => "macos",
            Self::Linux => "linux",
        }
    }
}

/// A CPU architecture.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Arch {
    /// Apple Silicon, or 64-bit ARM on Linux.
    Aarch64,
    /// Intel or AMD 64-bit.
    X86_64,
}

impl Arch {
    /// Rust target triple on `os`.
    pub const fn triple(self, os: Os) -> &'static str {
        match (self, os) {
            (Self::Aarch64, Os::MacOs) => "aarch64-apple-darwin",
            (Self::X86_64, Os::MacOs) => "x86_64-apple-darwin",
            (Self::Aarch64, Os::Linux) => "aarch64-unknown-linux-gnu",
            (Self::X86_64, Os::Linux) => "x86_64-unknown-linux-gnu",
        }
    }

    /// The architecture of the machine running xtask.
    pub fn host() -> Result<Self> {
        Self::from_const(std::env::consts::ARCH)
    }

    fn from_const(arch: &str) -> Result<Self> {
        match arch {
            "aarch64" => Ok(Self::Aarch64),
            "x86_64" => Ok(Self::X86_64),
            _ => bail!("`bundle` builds for aarch64 or x86_64 (this host is {arch})"),
        }
    }
}

/// The `--target` argument (macOS only; Linux builds for the host).
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum TargetArg {
    /// Apple Silicon only.
    #[value(name = "aarch64-apple-darwin")]
    Aarch64,
    /// Intel only.
    #[value(name = "x86_64-apple-darwin")]
    X86_64,
    /// Both, merged with `lipo`.
    #[value(name = "universal")]
    Universal,
}

/// What to build: one architecture or both.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    /// One architecture.
    Single(Arch),
    /// Fat binaries holding both.
    Universal,
}

impl Target {
    /// Resolves `--target`; without it, the host architecture.
    pub fn select(arg: Option<TargetArg>) -> Result<Self> {
        Self::select_for(arg, Arch::host)
    }

    fn select_for(arg: Option<TargetArg>, host: impl FnOnce() -> Result<Arch>) -> Result<Self> {
        Ok(match arg {
            Some(TargetArg::Aarch64) => Self::Single(Arch::Aarch64),
            Some(TargetArg::X86_64) => Self::Single(Arch::X86_64),
            Some(TargetArg::Universal) => Self::Universal,
            None => Self::Single(host()?),
        })
    }

    /// Architectures that must be compiled, in a stable order.
    pub fn arches(self) -> Vec<Arch> {
        match self {
            Self::Single(arch) => vec![arch],
            Self::Universal => vec![Arch::Aarch64, Arch::X86_64],
        }
    }

    /// The `<arch>` part of the zip name.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Single(Arch::Aarch64) => "aarch64",
            Self::Single(Arch::X86_64) => "x86_64",
            Self::Universal => "universal",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_targets_win_over_the_host() {
        let host = || Ok(Arch::Aarch64);
        assert_eq!(
            Target::select_for(Some(TargetArg::X86_64), host).expect("x86"),
            Target::Single(Arch::X86_64)
        );
        assert_eq!(
            Target::select_for(Some(TargetArg::Universal), host).expect("fat"),
            Target::Universal
        );
        assert_eq!(
            Target::select_for(None, host).expect("host"),
            Target::Single(Arch::Aarch64)
        );
    }

    #[test]
    fn universal_builds_both_arches_in_order() {
        assert_eq!(Target::Universal.arches(), [Arch::Aarch64, Arch::X86_64]);
        assert_eq!(Target::Single(Arch::X86_64).arches(), [Arch::X86_64]);
    }

    #[test]
    fn triples_and_labels() {
        let triples: Vec<_> = [Os::MacOs, Os::Linux]
            .into_iter()
            .flat_map(|os| [Arch::Aarch64, Arch::X86_64].map(|arch| arch.triple(os)))
            .collect();
        assert_eq!(
            triples,
            [
                "aarch64-apple-darwin",
                "x86_64-apple-darwin",
                "aarch64-unknown-linux-gnu",
                "x86_64-unknown-linux-gnu"
            ]
        );
        assert_eq!((Os::MacOs.label(), Os::Linux.label()), ("macos", "linux"));
        assert_eq!(Target::Universal.label(), "universal");
        assert_eq!(Target::Single(Arch::Aarch64).label(), "aarch64");
        assert_eq!(Target::Single(Arch::X86_64).label(), "x86_64");
    }

    #[test]
    fn macos_and_linux_hosts_are_accepted_others_refused() {
        assert_eq!(Os::from_const("macos").expect("mac"), Os::MacOs);
        assert_eq!(Os::from_const("linux").expect("linux"), Os::Linux);
        let err = Os::from_const("windows").expect_err("windows");
        assert_eq!(
            err.to_string(),
            "`bundle` runs on macOS or Linux (this host is windows)"
        );
        assert_eq!(Arch::from_const("aarch64").expect("arm"), Arch::Aarch64);
        assert_eq!(Arch::from_const("x86_64").expect("intel"), Arch::X86_64);
        let err = Arch::from_const("riscv64").expect_err("riscv");
        assert_eq!(
            err.to_string(),
            "`bundle` builds for aarch64 or x86_64 (this host is riscv64)"
        );
    }

    #[test]
    fn target_names_on_the_command_line() {
        let names: Vec<_> = TargetArg::value_variants()
            .iter()
            .filter_map(ValueEnum::to_possible_value)
            .map(|v| v.get_name().to_owned())
            .collect();
        assert_eq!(
            names,
            ["aarch64-apple-darwin", "x86_64-apple-darwin", "universal"]
        );
    }
}
