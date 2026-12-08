//! The public declarations of the package's handwritten TypeScript, for the
//! API dump: what an entry (`src/index.ts`, `src/browser.ts`) exports itself
//! and re-exports by name from the runtime's files, as a declaration file
//! would declare them, with their docs and without their bodies.
//!
//! The sources are formatted (dprint), so a declaration's extent follows
//! from its lines' indents: a top-level declaration ends at the line that
//! closes it at no indent, and a class's member at two spaces.

use std::path::Path;

/// The package's handwritten sources, relative to the repository.
pub const SOURCES: &str = "bindings/typescript/src";

/// The entries whose public declarations the dump lists, each under the
/// section that it names, relative to [`SOURCES`].
pub(crate) const ENTRIES: &[(&str, &str)] = &[("runtime", "index.ts"), ("browser", "browser.ts")];

/// The handwritten sources that the dump reads, relative to [`SOURCES`],
/// with their text: each `.ts` file outside `generated/`, in order of path.
///
/// # Errors
///
/// When a file can't be read.
pub fn read_sources(repo: &Path) -> Result<Vec<(String, String)>, String> {
    let root = repo.join(SOURCES);
    let mut files = Vec::new();
    let mut dirs = vec![root.clone()];
    while let Some(dir) = dirs.pop() {
        let entries = std::fs::read_dir(&dir).map_err(|error| format!("{}: {error}", dir.display()))?;
        for entry in entries.flatten() {
            let path = entry.path();
            let name =
                path.strip_prefix(&root).map_err(|error| error.to_string())?.to_string_lossy().replace('\\', "/");
            if path.is_dir() {
                if name != "generated" {
                    dirs.push(path);
                }
            } else if path.extension().is_some_and(|extension| extension == "ts") && !name.ends_with(".d.ts") {
                let text = std::fs::read_to_string(&path).map_err(|error| format!("{}: {error}", path.display()))?;
                files.push((name, text));
            }
        }
    }
    files.sort();
    Ok(files)
}

/// The declarations that `entry` exports itself, and those that it
/// re-exports by name from another of `sources`, in its order. Its
/// `export *`s, of the generated modules, are the dump's other sections.
///
/// # Errors
///
/// When `entry`, or a file that it re-exports from, isn't in `sources`, or
/// lacks a declaration that it names.
pub(crate) fn entry(sources: &[(String, String)], entry: &str) -> Result<String, String> {
    let text = source(sources, entry)?;
    let mut out: Vec<String> = Vec::new();
    for statement in statements(text) {
        let head = statement.head();
        if let Some(rest) = head.strip_prefix("export type {").or_else(|| head.strip_prefix("export {")) {
            let (names, from) =
                rest.split_once("} from").ok_or_else(|| format!("{entry}: `{head}` re-exports from nowhere"))?;
            let from = from.trim().trim_end_matches(';').trim_matches('"');
            let path = resolve(entry, from);
            let file = source(sources, &path)?;
            for name in names.split(',').map(str::trim).filter(|name| !name.is_empty()) {
                let name = name.strip_prefix("type ").unwrap_or(name);
                let declared = statements(file)
                    .into_iter()
                    .find(|statement| statement.declares() == Some(name))
                    .ok_or_else(|| format!("{path}: no exported declaration of `{name}`"))?;
                out.push(declared.declaration());
            }
        } else if statement.declares().is_some() {
            out.push(statement.declaration());
        }
    }
    Ok(out.join("\n\n"))
}

fn source<'s>(sources: &'s [(String, String)], path: &str) -> Result<&'s str, String> {
    sources
        .iter()
        .find(|(name, _)| name == path)
        .map(|(_, text)| text.as_str())
        .ok_or_else(|| format!("{SOURCES}/{path}: not found"))
}

/// The path of module specifier `from`, relative to `entry`'s directory.
fn resolve(entry: &str, from: &str) -> String {
    let mut parts: Vec<&str> = entry.split('/').collect();
    parts.pop();
    for part in from.split('/') {
        match part {
            "." => {}
            ".." => {
                parts.pop();
            }
            part => parts.push(part),
        }
    }
    parts.join("/")
}

/// A top-level statement: its doc comment's lines, and its own.
struct Statement<'t> {
    doc: Vec<&'t str>,
    lines: Vec<&'t str>,
}

/// The top-level statements of `text` that export something.
fn statements(text: &str) -> Vec<Statement<'_>> {
    let mut out = Vec::new();
    let mut lines = text.lines().peekable();
    let mut doc: Vec<&str> = Vec::new();
    while let Some(line) = lines.next() {
        if line.starts_with("/**") {
            doc = vec![line];
            let mut closed = line.contains("*/");
            while !closed {
                let Some(next) = lines.next() else { break };
                doc.push(next);
                closed = next.contains("*/");
            }
            continue;
        }
        if line.is_empty() || line.starts_with(' ') || line.starts_with('}') || line.starts_with("//") {
            if !line.starts_with(' ') && !line.starts_with('}') {
                doc.clear();
            }
            continue;
        }
        // A statement goes on until it closes what it opens, at a line
        // that ends with `;` or `}`.
        let mut own = vec![line];
        let mut depth = nesting(line);
        let ends = |line: &str, depth: i64| depth <= 0 && (line.ends_with(';') || line.ends_with('}'));
        let mut done = ends(line, depth);
        while !done {
            let Some(next) = lines.next() else { break };
            own.push(next);
            depth += nesting(next);
            done = ends(next, depth);
        }
        if line.starts_with("export ") {
            out.push(Statement { doc: core::mem::take(&mut doc), lines: own });
        } else {
            doc.clear();
        }
    }
    out
}

/// `signature` with each parameter that has a default, `name: T = value`,
/// optional instead, `name?: T`, as a declaration declares it.
fn declared_params(signature: &str) -> String {
    let Some(open) = signature.find('(') else { return signature.to_owned() };
    // Each top-level comma between the parameters, and the `)` that ends
    // them. An arrow's `>` closes nothing.
    let (mut depth, mut commas, mut close) = (0, Vec::new(), None);
    let mut previous = ' ';
    for (index, c) in signature.char_indices().skip(open) {
        match c {
            '(' | '[' | '{' | '<' => depth += 1,
            '>' if previous == '=' => {}
            ')' | ']' | '}' | '>' => {
                depth -= 1;
                if depth == 0 {
                    close = Some(index);
                    break;
                }
            }
            ',' if depth == 1 => commas.push(index),
            _ => {}
        }
        previous = c;
    }
    let Some(close) = close else { return signature.to_owned() };
    let mut bounds = vec![open];
    bounds.extend(commas);
    bounds.push(close);
    let params: Vec<String> = bounds
        .windows(2)
        .map(|pair| signature[pair[0] + 1..pair[1]].trim())
        .filter(|param| !param.is_empty())
        .map(|param| match param.split_once(" = ") {
            Some((declared, _)) => declared.replacen(':', "?:", 1),
            None => param.to_owned(),
        })
        .collect();
    format!("{}({}){}", &signature[..open], params.join(", "), &signature[close + 1..])
}

/// How many more brackets `line` opens than it closes.
fn nesting(line: &str) -> i64 {
    let count = |set: &[char]| i64::try_from(line.chars().filter(|c| set.contains(c)).count()).unwrap_or(0);
    count(&['{', '(', '[']) - count(&['}', ')', ']'])
}

impl Statement<'_> {
    /// The statement on one line.
    fn head(&self) -> String {
        self.lines.iter().map(|line| line.trim()).collect::<Vec<_>>().join(" ")
    }

    /// The name that the statement declares, if it declares one.
    fn declares(&self) -> Option<&str> {
        let line = self.lines.first()?;
        let rest = line.strip_prefix("export ")?;
        let rest = rest.strip_prefix("async ").unwrap_or(rest);
        let rest = ["class ", "interface ", "type ", "function ", "const "]
            .iter()
            .find_map(|keyword| rest.strip_prefix(keyword))?;
        let end = rest.find(|c: char| !(c.is_alphanumeric() || c == '_' || c == '$')).unwrap_or(rest.len());
        Some(&rest[..end])
    }

    /// The statement as a declaration file declares it.
    fn declaration(&self) -> String {
        let mut out: Vec<String> = self.doc.iter().map(|line| (*line).to_owned()).collect();
        let first = self.lines[0];
        let rest = first.strip_prefix("export ").unwrap_or(first);
        if rest.starts_with("interface ") || rest.starts_with("type ") {
            out.extend(self.lines.iter().map(|line| (*line).to_owned()));
        } else if rest.starts_with("class ") {
            out.extend(self.class());
        } else {
            // A function: its signature, up to its body.
            let head = declared_params(&Self::signature(&self.lines));
            let head = head.strip_prefix("export ").unwrap_or(&head);
            let head = head.strip_prefix("async ").unwrap_or(head);
            out.push(format!("export declare {head};"));
        }
        out.join("\n")
    }

    /// `lines`' text up to the `{` that opens a body, on one line.
    fn signature(lines: &[&str]) -> String {
        let mut head = String::new();
        for line in lines {
            let line = line.trim();
            let (part, body) = match line.strip_suffix('{') {
                Some(part) => (part.trim_end(), true),
                None => (line, line.ends_with("{}")),
            };
            let part = part.strip_suffix("{}").map_or(part, str::trim_end);
            if part.is_empty() {
                break;
            }
            if !head.is_empty() && !head.ends_with('(') && !part.starts_with(')') {
                head.push(' ');
            }
            head.push_str(part);
            if body {
                break;
            }
        }
        head.replace(",)", ")")
    }

    /// A class's declaration: its head, and each member that isn't private
    /// but its constructor, with its doc and without its body.
    fn class(&self) -> Vec<String> {
        let Some(open) = self.lines.iter().position(|line| line.trim_end().ends_with('{')) else {
            return self.lines.iter().map(|line| (*line).to_owned()).collect();
        };
        let head = Self::signature(&self.lines[..=open]);
        let head = head.strip_prefix("export ").unwrap_or(&head);
        let mut out = vec![format!("export declare {head} {{")];
        let body = &self.lines[open + 1..self.lines.len().saturating_sub(1)];
        let mut doc: Vec<&str> = Vec::new();
        let mut index = 0;
        while index < body.len() {
            let line = body[index];
            index += 1;
            let member = line.strip_prefix("  ").filter(|member| !member.starts_with(' '));
            let Some(member) = member else { continue };
            if member.starts_with("/**") {
                doc = vec![line];
                let mut closed = member.contains("*/");
                while !closed && index < body.len() {
                    doc.push(body[index]);
                    closed = body[index].contains("*/");
                    index += 1;
                }
                continue;
            }
            if member.is_empty() || member.starts_with("//") {
                continue;
            }
            // The member's lines, up to the `}` that closes its body.
            let mut own = vec![line];
            let opens = |line: &str| line.trim_end().ends_with('{');
            if opens(line) {
                while index < body.len() {
                    let next = body[index];
                    index += 1;
                    own.push(next);
                    if next.starts_with("  }") {
                        break;
                    }
                }
            } else {
                while !own.last().is_some_and(|last| last.ends_with(';') || last.ends_with("{}")) && index < body.len()
                {
                    let next = body[index];
                    index += 1;
                    own.push(next);
                    if opens(next) {
                        while index < body.len() {
                            let next = body[index];
                            index += 1;
                            own.push(next);
                            if next.starts_with("  }") {
                                break;
                            }
                        }
                        break;
                    }
                }
            }
            let private = member.starts_with("private ") || member.starts_with('#');
            let constructor = member.trim_start_matches("private ").starts_with("constructor(");
            if !private || constructor {
                out.extend(doc.iter().map(|line| (*line).to_owned()));
                let signature = declared_params(&Self::signature(&own));
                let signature = signature.strip_prefix("async ").unwrap_or(&signature);
                // A property's declaration, without its initializer.
                let signature = if own.len() == 1 && !opens(line) && !line.ends_with("{}") {
                    signature.split(" = ").next().unwrap_or(signature)
                } else {
                    signature
                };
                let signature = signature.trim_end_matches(';');
                out.push(format!("  {signature};"));
            }
            doc.clear();
        }
        out.push("}".to_owned());
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_parameter_with_a_default_is_optional() {
        let cases = [
            ("function f(a: A = {}, b?: B): void", "function f(a?: A, b?: B): void"),
            (
                "function g(spawn: () => Worker, n: number = 1): void",
                "function g(spawn: () => Worker, n?: number): void",
            ),
            ("function h(): void", "function h(): void"),
        ];
        for (signature, expected) in cases {
            assert_eq!(declared_params(signature), expected, "{signature}");
        }
    }

    #[test]
    fn an_entry_declares_what_it_exports_and_re_exports_by_name() {
        let sources = vec![
            (
                "index.ts".to_owned(),
                "// The entry.\n\nexport * from \"./generated/index.ts\";\nexport { Thing } from \"./runtime/thing.ts\";\n\n/** Says hi. */\nexport async function hello(\n  name: string,\n): Promise<void> {\n  await greet(name);\n}\n\nfunction greet(name: string): void {}\n"
                    .to_owned(),
            ),
            (
                "runtime/thing.ts".to_owned(),
                "/** A thing. */\nexport class Thing<T>\n  implements Iterable<T>\n{\n  #items: T[] = [];\n\n  /** Only the library makes one. */\n  private constructor() {}\n\n  /** How many. */\n  get count(): number {\n    return this.#items.length;\n  }\n\n  private hidden(): void {}\n\n  async next(): Promise<T> {\n    return this.#items[0];\n  }\n}\n\nexport function helper(): void {}\n"
                    .to_owned(),
            ),
        ];
        assert_eq!(
            entry(&sources, "index.ts").unwrap(),
            "/** A thing. */\nexport declare class Thing<T> implements Iterable<T> {\n  /** Only the library makes one. */\n  private constructor();\n  /** How many. */\n  get count(): number;\n  next(): Promise<T>;\n}\n\n/** Says hi. */\nexport declare function hello(name: string): Promise<void>;"
        );
    }
}
