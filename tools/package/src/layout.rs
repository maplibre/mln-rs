//! What an archive holds and where:
//!
//! ```text
//! maplibre-native-c-<version>-<platform>/
//!   manifest.json            the version, target, OS floor, files and link flags
//!   include/                 the C API's headers
//!   lib/                     the shared and static libraries (bin/ for a DLL)
//!   lib/pkgconfig/maplibre-native-c.pc
//!   licenses/LICENSE.md      the library's license
//!   licenses/<crate>-<version>/  the license files of each crate it's built from
//! ```

use std::path::PathBuf;

use serde::Serialize;

use crate::target::{Format, MinOs, Target};

/// The package's name, as archives, pkg-config and the manifest name it.
pub(crate) const NAME: &str = "maplibre-native-c";

/// The header that only this repository's bindings use, which isn't installed.
const UNINSTALLED_HEADER: &str = "maplibre_native_c/binding_support.h";

/// One file of an archive.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Entry {
    /// The path under the archive's top directory, with `/` separators.
    pub(crate) path: String,
    pub(crate) contents: Contents,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Contents {
    File { source: PathBuf, executable: bool },
    Text(String),
}

/// A crate that the library is built from.
#[derive(Debug, Serialize, PartialEq, Eq)]
pub(crate) struct Dependency {
    pub(crate) name: String,
    pub(crate) version: String,
    /// Its SPDX license expression, if its manifest has one.
    pub(crate) license: Option<String>,
    /// Its license files, outside the archive.
    #[serde(skip)]
    pub(crate) license_files: Vec<PathBuf>,
}

/// Everything an archive is laid out from.
pub(crate) struct Inputs {
    pub(crate) target: Target,
    pub(crate) version: String,
    pub(crate) commit: Option<String>,
    /// The `MLN_C_VERSION` that the headers declare.
    pub(crate) api_epoch: u32,
    /// The Android API level, for Android targets.
    pub(crate) android_api: Option<String>,
    pub(crate) shared: PathBuf,
    pub(crate) static_lib: PathBuf,
    pub(crate) import_lib: Option<PathBuf>,
    /// What a program that links the static library links too, as rustc
    /// reports it.
    pub(crate) native_static_libs: Vec<String>,
    /// The headers, as paths under the include directory with `/` separators,
    /// and their files.
    pub(crate) headers: Vec<(String, PathBuf)>,
    pub(crate) license: PathBuf,
    pub(crate) dependencies: Vec<Dependency>,
}

/// The archive's top directory, which is also its name without `.tar.gz`.
pub(crate) fn root(target: Target, version: &str) -> String {
    format!("{NAME}-{version}-{}", target.platform)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Manifest<'a> {
    name: &'static str,
    version: &'a str,
    commit: Option<&'a str>,
    api_epoch: u32,
    target: &'static str,
    platform: &'static str,
    minimum_os: Option<MinimumOs>,
    shared_library: String,
    import_library: Option<String>,
    static_library: String,
    static_link_args: &'a [String],
    dependencies: &'a [Dependency],
}

#[derive(Serialize)]
struct MinimumOs {
    name: &'static str,
    version: String,
}

/// The archive's files, in the order it holds them.
pub(crate) fn entries(inputs: &Inputs) -> Result<Vec<Entry>, String> {
    let target = inputs.target;
    let file = |path: String, source: &PathBuf, executable: bool| Entry {
        path,
        contents: Contents::File { source: source.clone(), executable },
    };
    let shared_dir = if target.format == Format::Coff { "bin" } else { "lib" };
    let shared = format!("{shared_dir}/{}", target.shared_library());
    let static_lib = format!("lib/{}", target.static_library());
    let import_lib = target.import_library().map(|name| format!("lib/{name}"));

    let manifest = Manifest {
        name: NAME,
        version: &inputs.version,
        commit: inputs.commit.as_deref(),
        api_epoch: inputs.api_epoch,
        target: target.triple,
        platform: target.platform,
        minimum_os: minimum_os(target, inputs.android_api.as_deref())?,
        shared_library: shared.clone(),
        import_library: import_lib.clone(),
        static_library: static_lib.clone(),
        static_link_args: &inputs.native_static_libs,
        dependencies: &inputs.dependencies,
    };
    let mut manifest =
        serde_json::to_string_pretty(&manifest).map_err(|e| format!("couldn't write the manifest: {e}"))?;
    manifest.push('\n');

    let mut entries = vec![Entry { path: "manifest.json".into(), contents: Contents::Text(manifest) }];
    entries.extend(
        inputs
            .headers
            .iter()
            .filter(|(path, _)| path != UNINSTALLED_HEADER)
            .map(|(path, source)| file(format!("include/{path}"), source, false)),
    );
    entries.push(file(shared, &inputs.shared, true));
    entries.push(file(static_lib, &inputs.static_lib, false));
    if let (Some(path), Some(source)) = (import_lib, &inputs.import_lib) {
        entries.push(file(path, source, false));
    }
    if target.format != Format::Coff {
        entries.push(Entry {
            path: format!("lib/pkgconfig/{NAME}.pc"),
            contents: Contents::Text(pkg_config(&inputs.version, &inputs.native_static_libs)),
        });
    }
    entries.push(file("licenses/LICENSE.md".into(), &inputs.license, false));
    for dependency in &inputs.dependencies {
        for source in &dependency.license_files {
            let name = source.file_name().ok_or_else(|| format!("{} names no file", source.display()))?;
            let path = format!("licenses/{}-{}/{}", dependency.name, dependency.version, name.to_string_lossy());
            entries.push(file(path, source, false));
        }
    }
    Ok(entries)
}

fn minimum_os(target: Target, android_api: Option<&str>) -> Result<Option<MinimumOs>, String> {
    Ok(match target.min_os {
        None => None,
        Some(MinOs::Apple { os, version, .. } | MinOs::Rust { os, version }) => {
            Some(MinimumOs { name: os, version: version.to_owned() })
        }
        Some(MinOs::Glibc { version }) => Some(MinimumOs { name: "glibc", version: version.to_owned() }),
        Some(MinOs::Android) => {
            let api = android_api
                .ok_or("an Android build needs MLN_ANDROID_API, as the target-android mise environment sets it")?;
            Some(MinimumOs { name: "Android API level", version: api.to_owned() })
        }
    })
}

/// The pkg-config file, which finds the archive's directories from its own.
fn pkg_config(version: &str, native_static_libs: &[String]) -> String {
    format!(
        "prefix=${{pcfiledir}}/../..
libdir=${{prefix}}/lib
includedir=${{prefix}}/include

Name: {NAME}
Description: The MapLibre Native C API, from mln-rs
Version: {version}
Cflags: -I${{includedir}}
Libs: -L${{libdir}} -lmaplibre_native_c
Libs.private: {}
",
        native_static_libs.join(" ")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn inputs(triple: &str) -> Inputs {
        Inputs {
            target: Target::find(triple).unwrap(),
            version: "1.2.3".into(),
            commit: Some("abc".into()),
            api_epoch: 0,
            android_api: None,
            shared: "out/shared".into(),
            static_lib: "out/static".into(),
            import_lib: triple.contains("windows").then(|| "out/import".into()),
            native_static_libs: vec!["-framework".into(), "Metal".into(), "-lSystem".into()],
            headers: vec![
                ("maplibre_native_c.h".into(), "inc/maplibre_native_c.h".into()),
                ("maplibre_native_c/base.h".into(), "inc/base.h".into()),
                (UNINSTALLED_HEADER.into(), "inc/binding_support.h".into()),
            ],
            license: "LICENSE.md".into(),
            dependencies: vec![Dependency {
                name: "serde".into(),
                version: "1.0.0".into(),
                license: Some("MIT OR Apache-2.0".into()),
                license_files: vec!["reg/serde/LICENSE-MIT".into()],
            }],
        }
    }

    fn paths(entries: &[Entry]) -> Vec<&str> {
        entries.iter().map(|entry| entry.path.as_str()).collect()
    }

    #[test]
    fn unix_archive_holds_libraries_headers_pkg_config_and_licenses() {
        let entries = entries(&inputs("aarch64-apple-darwin")).unwrap();
        assert_eq!(
            paths(&entries),
            [
                "manifest.json",
                "include/maplibre_native_c.h",
                "include/maplibre_native_c/base.h",
                "lib/libmaplibre_native_c.dylib",
                "lib/libmaplibre_native_c.a",
                "lib/pkgconfig/maplibre-native-c.pc",
                "licenses/LICENSE.md",
                "licenses/serde-1.0.0/LICENSE-MIT",
            ]
        );
        assert_eq!(entries[3].contents, Contents::File { source: "out/shared".into(), executable: true });
    }

    #[test]
    fn windows_archive_puts_the_dll_in_bin_beside_an_import_library() {
        let entries = entries(&inputs("x86_64-pc-windows-msvc")).unwrap();
        let paths = paths(&entries);
        assert!(paths.contains(&"bin/maplibre_native_c.dll"));
        assert!(paths.contains(&"lib/maplibre_native_c.dll.lib"));
        assert!(paths.contains(&"lib/maplibre_native_c.lib"));
        assert!(!paths.iter().any(|path| path.starts_with("lib/pkgconfig/")));
    }

    #[test]
    fn manifest_names_version_target_and_os_floor() {
        let entries = entries(&inputs("aarch64-apple-darwin")).unwrap();
        let Contents::Text(text) = &entries[0].contents else { panic!("manifest is text") };
        let manifest: serde_json::Value = serde_json::from_str(text).unwrap();
        assert_eq!(manifest["version"], "1.2.3");
        assert_eq!(manifest["target"], "aarch64-apple-darwin");
        assert_eq!(manifest["platform"], "macos-arm64");
        assert_eq!(manifest["minimumOs"], serde_json::json!({ "name": "macOS", "version": "14.0" }));
        assert_eq!(manifest["sharedLibrary"], "lib/libmaplibre_native_c.dylib");
        assert_eq!(manifest["staticLinkArgs"], serde_json::json!(["-framework", "Metal", "-lSystem"]));
        assert_eq!(
            manifest["dependencies"][0],
            serde_json::json!({
                "name": "serde",
                "version": "1.0.0",
                "license": "MIT OR Apache-2.0",
            })
        );
    }

    #[test]
    fn android_floor_comes_from_the_environment() {
        let mut android = inputs("aarch64-linux-android");
        assert!(entries(&android).is_err());
        android.android_api = Some("26".into());
        let entries = entries(&android).unwrap();
        let Contents::Text(text) = &entries[0].contents else { panic!("manifest is text") };
        assert!(text.contains("\"Android API level\""), "{text}");
    }

    #[test]
    fn pkg_config_points_into_the_archive() {
        let pc = pkg_config("1.2.3", &["-lm".into(), "-ldl".into()]);
        assert!(pc.starts_with("prefix=${pcfiledir}/../..\n"), "{pc}");
        assert!(pc.contains("\nLibs: -L${libdir} -lmaplibre_native_c\n"), "{pc}");
        assert!(pc.contains("\nLibs.private: -lm -ldl\n"), "{pc}");
    }
}
