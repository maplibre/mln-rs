//! The public declarations of a Swift source, without their bodies, for the
//! binding's API dump: each public declaration, a public enum's cases, and
//! the extensions that hold public members, nested as the source nests
//! them.

/// A type or extension that the source opens.
struct Scope {
    indent: usize,
    /// The declaration, as the dump lists it.
    header: String,
    /// Whether the dump lists the scope's public members.
    open: bool,
    /// Whether the dump lists the header already.
    listed: bool,
    /// Whether it is an enum, whose cases are as public as it is.
    public_enum: bool,
}

const CONTAINERS: &[&str] = &["class ", "struct ", "enum ", "extension ", "actor ", "protocol "];

/// The public API of `source`, a line for each declaration.
pub(crate) fn public_api(source: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut scopes: Vec<Scope> = Vec::new();
    let lines: Vec<&str> = source.lines().collect();
    let mut index = 0;
    while index < lines.len() {
        let line = lines[index];
        index += 1;
        let trimmed = line.trim_start();
        let indent = line.len() - trimmed.len();
        if trimmed.is_empty() || trimmed.starts_with("//") || trimmed.starts_with('@') && !trimmed.contains(' ') {
            continue;
        }
        if trimmed.starts_with('}') {
            if scopes.last().is_some_and(|scope| scope.indent == indent) {
                scopes.pop();
            }
            continue;
        }
        // The whole declaration, joined, as it may span lines.
        let mut text = trimmed.to_owned();
        while depth(&text) > 0 && index < lines.len() {
            text.push(' ');
            text.push_str(lines[index].trim());
            index += 1;
        }
        let text = text.replace("( ", "(").replace(" )", ")").replace(",)", ")");
        let declaration = strip_attributes(&text);
        let public = declaration.starts_with("public ") || declaration.starts_with("open ");
        let words: Vec<&str> = declaration.split_whitespace().collect();
        let container = words
            .iter()
            .take_while(|word| !word.contains('(') && !word.contains(':'))
            .position(|word| CONTAINERS.contains(&format!("{word} ").as_str()))
            .is_some_and(|position| {
                words[..position].iter().all(|word| {
                    ["public", "final", "private", "fileprivate", "internal", "indirect", "open"].contains(word)
                })
            })
            && text.ends_with('{');
        let enclosing_open = scopes.iter().all(|scope| scope.open);
        let case = trimmed.starts_with("case ") && scopes.last().is_some_and(|scope| scope.public_enum);
        let listed = enclosing_open && (public || case);
        if listed {
            for scope in &mut scopes {
                if !scope.listed {
                    out.push(format!("{}{}", "  ".repeat(scope.indent / 2), scope.header));
                    scope.listed = true;
                }
            }
            out.push(format!("{}{}", "  ".repeat(scopes.len()), body_stripped(declaration)));
        }
        if container {
            let extension = words.contains(&"extension");
            scopes.push(Scope {
                indent,
                header: body_stripped(&text),
                open: enclosing_open && (public || extension),
                listed,
                public_enum: public && words.contains(&"enum"),
            });
        } else if text.ends_with('{') {
            // A body: skip to its end.
            let mut open = 1usize;
            while index < lines.len() && open > 0 {
                let body = lines[index];
                index += 1;
                open += body.matches('{').count();
                open = open.saturating_sub(body.matches('}').count());
            }
        }
    }
    out
}

/// How many more parentheses and brackets `text` opens than it closes.
fn depth(text: &str) -> i32 {
    let mut depth = 0;
    for char in text.chars() {
        match char {
            '(' | '[' => depth += 1,
            ')' | ']' => depth -= 1,
            _ => {}
        }
    }
    depth
}

/// `text` without its leading attributes, such as `@discardableResult`.
fn strip_attributes(text: &str) -> &str {
    let mut text = text;
    while text.starts_with('@') {
        match text.split_once(' ') {
            Some((_, rest)) => text = rest.trim_start(),
            None => return text,
        }
    }
    text
}

/// A declaration without its body: up to the brace that opens it.
fn body_stripped(text: &str) -> String {
    let mut depth = 0;
    for (index, char) in text.char_indices() {
        match char {
            '(' | '[' => depth += 1,
            ')' | ']' => depth -= 1,
            '{' if depth == 0 => return text[..index].trim_end().to_owned(),
            _ => {}
        }
    }
    text.trim_end().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_dump_lists_public_declarations_without_bodies() {
        let source = "\
/// A thing.
public final class Thing: Sendable {
  let handle: Handle

  init(owning raw: UInt64) {
    handle = Handle(raw)
  }

  /// Does it.
  @discardableResult
  public func run(
    first: Int,
    second: String = \"\"
  ) throws(MapLibreError) -> Pending<Void> {
    if first > 0 {
      return x
    }
  }
}

extension Thing {
  func hidden() {}
}

extension Other {
  public static let x = Other(rawValue: 1)
}

public enum Shape: Sendable {
  case circle(Double)
  case none
}
";
        assert_eq!(
            public_api(source),
            [
                "public final class Thing: Sendable",
                "  public func run(first: Int, second: String = \"\") throws(MapLibreError) -> Pending<Void>",
                "extension Other",
                "  public static let x = Other(rawValue: 1)",
                "public enum Shape: Sendable",
                "  case circle(Double)",
                "  case none",
            ]
        );
    }
}
