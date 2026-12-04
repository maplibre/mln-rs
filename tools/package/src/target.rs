//! The targets that the C library is packaged for: each one's archive name,
//! object format, library files and the oldest OS it runs on.

/// How a target's linker and archiver lay out symbols, which decides how the
/// tool narrows and checks them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Format {
    Elf,
    MachO,
    Coff,
}

/// The oldest OS release that a target's library loads on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MinOs {
    /// An Apple OS, whose deployment target the build sets through `env`.
    Apple { os: &'static str, version: &'static str, env: &'static str, ld_platform: &'static str },
    /// glibc, which the build links against through cargo-zigbuild's stubs.
    Glibc { version: &'static str },
    /// The Android API level of the NDK compilers that the target-android mise
    /// environment selects with `MLN_ANDROID_API`.
    Android,
    /// The floor of Rust's own target, which the build doesn't lower.
    Rust { os: &'static str, version: &'static str },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Target {
    /// Rust's target triple.
    pub(crate) triple: &'static str,
    /// The archive's platform name, as in `maplibre-native-c-<version>-<platform>`.
    pub(crate) platform: &'static str,
    pub(crate) format: Format,
    pub(crate) min_os: Option<MinOs>,
}

const MACOS: MinOs =
    MinOs::Apple { os: "macOS", version: "14.0", env: "MACOSX_DEPLOYMENT_TARGET", ld_platform: "macos" };
const IOS: MinOs = MinOs::Apple { os: "iOS", version: "15.0", env: "IPHONEOS_DEPLOYMENT_TARGET", ld_platform: "ios" };
const IOS_SIMULATOR: MinOs =
    MinOs::Apple { os: "iOS", version: "15.0", env: "IPHONEOS_DEPLOYMENT_TARGET", ld_platform: "ios-simulator" };
const VISIONOS: MinOs =
    MinOs::Apple { os: "visionOS", version: "1.0", env: "XROS_DEPLOYMENT_TARGET", ld_platform: "xros" };
const VISIONOS_SIMULATOR: MinOs =
    MinOs::Apple { os: "visionOS", version: "1.0", env: "XROS_DEPLOYMENT_TARGET", ld_platform: "xros-simulator" };
const GLIBC: MinOs = MinOs::Glibc { version: "2.17" };
const WINDOWS: MinOs = MinOs::Rust { os: "Windows", version: "10" };

/// Every target the tool packages for.
pub(crate) const TARGETS: &[Target] = &[
    Target { triple: "aarch64-apple-darwin", platform: "macos-arm64", format: Format::MachO, min_os: Some(MACOS) },
    Target { triple: "x86_64-apple-darwin", platform: "macos-x64", format: Format::MachO, min_os: Some(MACOS) },
    Target { triple: "aarch64-apple-ios", platform: "ios-arm64", format: Format::MachO, min_os: Some(IOS) },
    Target {
        triple: "aarch64-apple-ios-sim",
        platform: "ios-simulator-arm64",
        format: Format::MachO,
        min_os: Some(IOS_SIMULATOR),
    },
    Target {
        triple: "aarch64-apple-visionos",
        platform: "visionos-arm64",
        format: Format::MachO,
        min_os: Some(VISIONOS),
    },
    Target {
        triple: "aarch64-apple-visionos-sim",
        platform: "visionos-simulator-arm64",
        format: Format::MachO,
        min_os: Some(VISIONOS_SIMULATOR),
    },
    Target { triple: "x86_64-unknown-linux-gnu", platform: "linux-x64", format: Format::Elf, min_os: Some(GLIBC) },
    Target { triple: "aarch64-unknown-linux-gnu", platform: "linux-arm64", format: Format::Elf, min_os: Some(GLIBC) },
    Target {
        triple: "aarch64-linux-android",
        platform: "android-arm64-v8a",
        format: Format::Elf,
        min_os: Some(MinOs::Android),
    },
    Target {
        triple: "armv7-linux-androideabi",
        platform: "android-armeabi-v7a",
        format: Format::Elf,
        min_os: Some(MinOs::Android),
    },
    Target {
        triple: "x86_64-linux-android",
        platform: "android-x86_64",
        format: Format::Elf,
        min_os: Some(MinOs::Android),
    },
    Target { triple: "i686-linux-android", platform: "android-x86", format: Format::Elf, min_os: Some(MinOs::Android) },
    Target { triple: "aarch64-unknown-linux-ohos", platform: "ohos-arm64", format: Format::Elf, min_os: None },
    Target { triple: "x86_64-unknown-linux-ohos", platform: "ohos-x64", format: Format::Elf, min_os: None },
    Target { triple: "x86_64-unknown-freebsd", platform: "freebsd-x64", format: Format::Elf, min_os: None },
    Target { triple: "x86_64-pc-windows-msvc", platform: "windows-x64", format: Format::Coff, min_os: Some(WINDOWS) },
    Target {
        triple: "aarch64-pc-windows-msvc",
        platform: "windows-arm64",
        format: Format::Coff,
        min_os: Some(WINDOWS),
    },
];

impl Target {
    /// The target named by its Rust triple or its platform name.
    pub(crate) fn find(name: &str) -> Option<Self> {
        TARGETS.iter().copied().find(|target| target.triple == name || target.platform == name)
    }

    /// The architecture that Apple's `ld -arch` names.
    pub(crate) fn apple_arch(self) -> &'static str {
        if self.triple.starts_with("x86_64") { "x86_64" } else { "arm64" }
    }

    /// Whether the build narrows the shared library's exports through the
    /// linker wrapper (`crate::linker`). MSVC's link.exe, which rustc finds on
    /// its own, can't be wrapped; its export list carries no other crates'
    /// symbols on the targets above.
    pub(crate) fn wraps_linker(self) -> bool {
        self.format != Format::Coff
    }

    /// The shared library, as Cargo names it and as the archive places it.
    pub(crate) fn shared_library(self) -> &'static str {
        match self.format {
            Format::Elf => "libmaplibre_native_c.so",
            Format::MachO => "libmaplibre_native_c.dylib",
            Format::Coff => "maplibre_native_c.dll",
        }
    }

    /// The static library.
    pub(crate) fn static_library(self) -> &'static str {
        match self.format {
            Format::Elf | Format::MachO => "libmaplibre_native_c.a",
            Format::Coff => "maplibre_native_c.lib",
        }
    }

    /// The import library that a Windows program links to load the DLL.
    pub(crate) fn import_library(self) -> Option<&'static str> {
        (self.format == Format::Coff).then_some("maplibre_native_c.dll.lib")
    }

    /// The rustc arguments that give the shared library the name it is
    /// installed under, so that programs linked against it find it there.
    pub(crate) fn shared_link_args(self) -> Vec<String> {
        let link_arg = |arg: &str| ["-C".to_owned(), format!("link-arg={arg}")];
        match self.format {
            Format::Elf => link_arg(&format!("-Wl,-soname,{}", self.shared_library())).to_vec(),
            Format::MachO => [
                link_arg(&format!("-Wl,-install_name,@rpath/{}", self.shared_library())),
                // Room for a host to rewrite the install name to a longer path.
                link_arg("-Wl,-headerpad_max_install_names"),
            ]
            .concat(),
            Format::Coff => Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_target_has_a_unique_triple_and_platform() {
        let mut names: Vec<&str> = TARGETS.iter().flat_map(|t| [t.triple, t.platform]).collect();
        let count = names.len();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), count);
    }

    #[test]
    fn find_takes_a_triple_or_a_platform() {
        for (name, triple) in [
            ("aarch64-apple-darwin", Some("aarch64-apple-darwin")),
            ("macos-arm64", Some("aarch64-apple-darwin")),
            ("linux-x64", Some("x86_64-unknown-linux-gnu")),
            ("wasm32-unknown-unknown", None),
        ] {
            assert_eq!(Target::find(name).map(|t| t.triple), triple, "{name}");
        }
    }
}
