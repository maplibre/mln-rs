//! The C API's functions as the headers declare them, and the symbols that a
//! built library makes visible to the programs that link it.

use std::collections::BTreeSet;
use std::path::Path;

use object::read::archive::ArchiveFile;
use object::{Object as _, ObjectSymbol as _};

use crate::linker::PREFIX;
use crate::target::Format;

/// The names of the functions that the headers under `include` declare with
/// `MLN_API`.
pub(crate) fn declared(include: &Path) -> Result<BTreeSet<String>, String> {
    let mut names = BTreeSet::new();
    for header in headers(include)? {
        let text = std::fs::read_to_string(&header).map_err(|e| format!("couldn't read {}: {e}", header.display()))?;
        names.extend(declarations(&text));
    }
    if names.is_empty() {
        return Err(format!("{} declares no MLN_API function", include.display()));
    }
    Ok(names)
}

/// Every `.h` file under `dir`, in a stable order.
pub(crate) fn headers(dir: &Path) -> Result<Vec<std::path::PathBuf>, String> {
    let mut found = Vec::new();
    let mut pending = vec![dir.to_path_buf()];
    while let Some(dir) = pending.pop() {
        let entries = std::fs::read_dir(&dir).map_err(|e| format!("couldn't read {}: {e}", dir.display()))?;
        for entry in entries {
            let path = entry.map_err(|e| format!("couldn't read {}: {e}", dir.display()))?.path();
            if path.is_dir() {
                pending.push(path);
            } else if path.extension().is_some_and(|ext| ext == "h") {
                found.push(path);
            }
        }
    }
    found.sort();
    Ok(found)
}

/// The function names in a header's `MLN_API <type> <name>(` declarations.
fn declarations(text: &str) -> impl Iterator<Item = String> + '_ {
    text.match_indices("MLN_API").filter_map(|(start, _)| {
        let line_start = text[..start].rfind('\n').map_or(0, |i| i + 1);
        if text[line_start..start].trim_start().starts_with('#') {
            return None;
        }
        let rest = &text[start + "MLN_API".len()..];
        let before_paren = &rest[..rest.find(['(', ';'])?];
        let name = before_paren.rsplit(|c: char| !(c.is_ascii_alphanumeric() || c == '_')).next()?;
        name.starts_with(PREFIX).then(|| name.to_owned())
    })
}

/// The symbols that a shared library exports, as C names them.
pub(crate) fn exported(path: &Path, format: Format) -> Result<BTreeSet<String>, String> {
    let data = std::fs::read(path).map_err(|e| format!("couldn't read {}: {e}", path.display()))?;
    let file = object::File::parse(&*data).map_err(|e| format!("couldn't parse {}: {e}", path.display()))?;
    let exports = file.exports().map_err(|e| format!("couldn't read the exports of {}: {e}", path.display()))?;
    Ok(exports.iter().map(|export| c_name(export.name(), format)).collect())
}

/// The global symbols that a static library's objects define, as C names
/// them: the ones that a program linking it can see and collide with.
pub(crate) fn global(path: &Path, format: Format) -> Result<BTreeSet<String>, String> {
    let data = std::fs::read(path).map_err(|e| format!("couldn't read {}: {e}", path.display()))?;
    let archive = ArchiveFile::parse(&*data).map_err(|e| format!("couldn't parse {}: {e}", path.display()))?;
    let mut names = BTreeSet::new();
    for member in archive.members() {
        let member = member.map_err(|e| format!("couldn't read {}: {e}", path.display()))?;
        let bytes = member.data(&*data).map_err(|e| format!("couldn't read {}: {e}", path.display()))?;
        // A member that isn't an object, such as a symbol table, defines
        // nothing.
        let Ok(object) = object::File::parse(bytes) else { continue };
        for symbol in object.symbols() {
            if symbol.is_global() && symbol.is_definition() {
                let name = symbol.name_bytes().map_err(|e| format!("couldn't read {}: {e}", path.display()))?;
                names.insert(c_name(name, format));
            }
        }
    }
    Ok(names)
}

/// A symbol's name without the leading underscore that Mach-O adds to C's.
fn c_name(name: &[u8], format: Format) -> String {
    let name = String::from_utf8_lossy(name);
    match format {
        Format::MachO => name.strip_prefix('_').unwrap_or(&name).to_owned(),
        Format::Elf | Format::Coff => name.into_owned(),
    }
}

/// Fails unless `visible`, what `library` lets programs see, is exactly the
/// declared API.
pub(crate) fn check(library: &str, declared: &BTreeSet<String>, visible: &BTreeSet<String>) -> Result<(), String> {
    let extra: Vec<&str> = visible.difference(declared).map(String::as_str).collect();
    let missing: Vec<&str> = declared.difference(visible).map(String::as_str).collect();
    if extra.is_empty() && missing.is_empty() {
        return Ok(());
    }
    let mut lines = vec![format!("{library} doesn't make exactly the C API's functions visible")];
    for (what, names) in
        [("exposes symbols the headers don't declare", extra), ("lacks functions the headers declare", missing)]
    {
        if !names.is_empty() {
            let shown = names.iter().take(20).copied().collect::<Vec<_>>().join(", ");
            let more = if names.len() > 20 { format!(" and {} more", names.len() - 20) } else { String::new() };
            lines.push(format!("  {what}: {shown}{more}"));
        }
    }
    Err(lines.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(names: &[&str]) -> BTreeSet<String> {
        names.iter().map(|&name| name.to_owned()).collect()
    }

    #[test]
    fn declarations_are_the_mln_api_functions() {
        let header = r#"
#if defined(MLN_STATIC)
#define MLN_API
#else
#define MLN_API __attribute__((visibility("default")))
#endif
/** Calls MLN_API functions; see mln_map_create(). */
MLN_API uint32_t mln_c_version(void) MLN_NOEXCEPT;
MLN_API const mln_status*
mln_map_create(mln_runtime runtime, mln_map* out_map) MLN_NOEXCEPT;
typedef void (*mln_log_callback)(void* user_data);
"#;
        assert_eq!(declarations(header).collect::<BTreeSet<_>>(), set(&["mln_c_version", "mln_map_create"]));
    }

    #[test]
    fn check_reports_extra_and_missing_symbols() {
        let declared = set(&["mln_a", "mln_b"]);
        assert!(check("lib", &declared, &set(&["mln_a", "mln_b"])).is_ok());
        let error = check("lib", &declared, &set(&["mln_a", "__CLASS_Layer"])).unwrap_err();
        assert!(error.contains("exposes symbols the headers don't declare: __CLASS_Layer"), "{error}");
        assert!(error.contains("lacks functions the headers declare: mln_b"), "{error}");
    }

    #[test]
    fn c_name_drops_mach_o_underscore() {
        assert_eq!(c_name(b"_mln_a", Format::MachO), "mln_a");
        assert_eq!(c_name(b"mln_a", Format::Elf), "mln_a");
    }
}
