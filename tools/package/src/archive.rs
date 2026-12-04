//! Writes an archive as a gzipped tarball whose entries carry no owner or
//! time of their own, so that two packagings of one build are identical.

use std::fs::File;
use std::io::{BufWriter, Write as _};
use std::path::Path;

use flate2::Compression;
use flate2::write::GzEncoder;

use crate::layout::{Contents, Entry};

/// Writes `entries` under the directory `root` to `path`.
pub(crate) fn write(path: &Path, root: &str, entries: &[Entry]) -> Result<(), String> {
    let error = |e: std::io::Error| format!("couldn't write {}: {e}", path.display());
    let file = File::create(path).map_err(error)?;
    let mut tar = tar::Builder::new(GzEncoder::new(BufWriter::new(file), Compression::best()));
    for entry in entries {
        let data = match &entry.contents {
            Contents::File { source, .. } => {
                std::fs::read(source).map_err(|e| format!("couldn't read {}: {e}", source.display()))?
            }
            Contents::Text(text) => text.clone().into_bytes(),
        };
        let executable = matches!(entry.contents, Contents::File { executable: true, .. });
        let mut header = tar::Header::new_gnu();
        header.set_size(data.len() as u64);
        header.set_mode(if executable { 0o755 } else { 0o644 });
        header.set_mtime(0);
        header.set_uid(0);
        header.set_gid(0);
        header.set_entry_type(tar::EntryType::Regular);
        tar.append_data(&mut header, format!("{root}/{}", entry.path), &*data).map_err(error)?;
    }
    tar.into_inner().map_err(error)?.finish().map_err(error)?.flush().map_err(error)
}

#[cfg(test)]
mod tests {
    use std::io::Read as _;

    use super::*;

    #[test]
    fn archive_holds_entries_under_root_with_fixed_metadata() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("lib.so");
        std::fs::write(&source, b"ELF").unwrap();
        let entries = [
            Entry { path: "manifest.json".into(), contents: Contents::Text("{}\n".into()) },
            Entry { path: "lib/lib.so".into(), contents: Contents::File { source, executable: true } },
        ];
        let path = dir.path().join("out.tar.gz");
        write(&path, "pkg-1.0-linux-x64", &entries).unwrap();

        let mut archive = tar::Archive::new(flate2::read::GzDecoder::new(File::open(&path).unwrap()));
        let mut read = Vec::new();
        for entry in archive.entries().unwrap() {
            let mut entry = entry.unwrap();
            let header = entry.header();
            let summary =
                (entry.path().unwrap().display().to_string(), header.mode().unwrap(), header.mtime().unwrap());
            let mut contents = String::new();
            entry.read_to_string(&mut contents).unwrap();
            read.push((summary, contents));
        }
        assert_eq!(
            read,
            [
                (("pkg-1.0-linux-x64/manifest.json".to_owned(), 0o644, 0), "{}\n".to_owned()),
                (("pkg-1.0-linux-x64/lib/lib.so".to_owned(), 0o755, 0), "ELF".to_owned()),
            ]
        );
    }
}
