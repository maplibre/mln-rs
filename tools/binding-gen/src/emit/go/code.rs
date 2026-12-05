//! Go source as gofmt writes it: tab-indented blocks, the columns that
//! gofmt aligns in runs of struct fields and constants, and the imports
//! that a file's code uses.

use std::fmt::Write as _;

/// The separator of the cells of a line whose cells gofmt aligns, such as a
/// struct field's name and type, which [`align`] replaces with spaces.
pub(crate) const CELL: char = '\u{1}';

/// Statements at an indent of tabs.
#[derive(Default)]
pub(crate) struct Body {
    lines: Vec<String>,
    indent: usize,
}

impl Body {
    pub(crate) fn new(indent: usize) -> Self {
        Self { lines: Vec::new(), indent }
    }

    /// Adds `text`'s lines at the current indent, a line that is empty
    /// without it.
    pub(crate) fn line(&mut self, text: impl AsRef<str>) {
        for line in text.as_ref().lines() {
            if line.is_empty() {
                self.lines.push(String::new());
            } else {
                self.lines.push(format!("{}{line}", "\t".repeat(self.indent)));
            }
        }
    }

    /// Adds `text`, which opens a block, and indents what follows.
    pub(crate) fn open(&mut self, text: impl AsRef<str>) {
        self.line(text);
        self.indent += 1;
    }

    /// Closes a block with `text`.
    pub(crate) fn close(&mut self, text: impl AsRef<str>) {
        self.indent = self.indent.saturating_sub(1);
        self.line(text);
    }

    /// Indents what follows one tab less.
    pub(crate) fn dedent(&mut self) {
        self.indent = self.indent.saturating_sub(1);
    }

    /// Indents what follows one tab more.
    pub(crate) fn indent(&mut self) {
        self.indent += 1;
    }

    /// Closes a block with `}`.
    pub(crate) fn end(&mut self) {
        self.close("}");
    }

    /// The lines that `body` holds, as this body's.
    pub(crate) fn extend(&mut self, body: Body) {
        self.lines.extend(body.lines);
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }

    pub(crate) fn text(&self) -> String {
        let mut out = String::new();
        for line in &self.lines {
            out.push_str(line);
            out.push('\n');
        }
        out
    }
}

/// `source` with its cells aligned as gofmt's tabwriter aligns them: in
/// each run of consecutive lines that have a cell, each column but a line's
/// last cell is as wide as its widest cell and a space.
pub(crate) fn align(source: &str) -> String {
    let lines: Vec<&str> = source.lines().collect();
    let mut out = String::with_capacity(source.len());
    let mut at = 0;
    while at < lines.len() {
        if !lines[at].contains(CELL) {
            out.push_str(lines[at]);
            out.push('\n');
            at += 1;
            continue;
        }
        let start = at;
        while at < lines.len() && lines[at].contains(CELL) {
            at += 1;
        }
        let mut cells: Vec<Vec<String>> =
            lines[start..at].iter().map(|line| line.split(CELL).map(str::to_owned).collect()).collect();
        let columns = cells.iter().map(Vec::len).max().unwrap_or(0);
        for column in 0..columns.saturating_sub(1) {
            let mut row = 0;
            while row < cells.len() {
                if cells[row].len() <= column + 1 {
                    row += 1;
                    continue;
                }
                let first = row;
                while row < cells.len() && cells[row].len() > column + 1 {
                    row += 1;
                }
                let width = cells[first..row].iter().map(|cells| cells[column].chars().count()).max().unwrap_or(0);
                for cells in &mut cells[first..row] {
                    let pad = width - cells[column].chars().count() + 1;
                    cells[column].push_str(&" ".repeat(pad));
                }
            }
        }
        for cells in cells {
            out.push_str(&cells.concat());
            out.push('\n');
        }
    }
    out
}

/// The standard packages that generated code may use, by the prefix that
/// marks their use.
const PACKAGES: &[(&str, &str)] = &[
    ("context.", "context"),
    ("json.", "encoding/json"),
    ("runtime.", "runtime"),
    ("strconv.", "strconv"),
    ("sync.", "sync"),
    ("unsafe.", "unsafe"),
];

/// The import block of the packages that `code` uses, in gofmt's order.
pub(crate) fn imports(code: &str) -> String {
    let used: Vec<&str> =
        PACKAGES.iter().filter(|(prefix, _)| uses(code, prefix)).map(|(_, package)| *package).collect();
    match used.as_slice() {
        [] => String::new(),
        [one] => format!("import \"{one}\"\n"),
        many => {
            let mut sorted = many.to_vec();
            sorted.sort_unstable();
            let mut out = String::from("import (\n");
            for package in sorted {
                let _ = writeln!(out, "\t\"{package}\"");
            }
            out.push_str(")\n");
            out
        }
    }
}

/// Whether `code` has `prefix` after a character that can't end an
/// identifier, outside comments.
fn uses(code: &str, prefix: &str) -> bool {
    code.lines().filter(|line| !line.trim_start().starts_with("//")).any(|line| {
        line.match_indices(prefix).any(|(at, _)| {
            !line[..at].chars().next_back().is_some_and(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.')
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cells_align_in_runs_as_gofmt_aligns_them() {
        let source = "type T struct {\n\tA\u{1}int\n\t// B.\n\tBbbbbb\u{1}string\n\tC\u{1}int\n}\nconst \
                      (\n\tX\u{1}T\u{1}= 1\n\tYyy\u{1}T\u{1}= 2\n)\n";
        assert_eq!(
            align(source),
            "type T struct {\n\tA int\n\t// B.\n\tBbbbbb string\n\tC      int\n}\nconst (\n\tX   T = 1\n\tYyy T = \
             2\n)\n"
        );
    }

    #[test]
    fn imports_are_the_packages_that_code_uses() {
        assert_eq!(imports("x := 1\n"), "");
        assert_eq!(imports("// runtime.KeepAlive\nunsafe.Pointer(p)\n"), "import \"unsafe\"\n");
        assert_eq!(
            imports("runtime.KeepAlive(x)\nvar m json.RawMessage\nraw.unsafe.x\n"),
            "import (\n\t\"encoding/json\"\n\t\"runtime\"\n)\n"
        );
    }
}
