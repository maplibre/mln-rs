//! The public API dump of C++ source: its public declarations, one to a
//! line, without their bodies, docs, initializer lists or out-of-class
//! definitions, and without the `detail` namespaces. It reads the source as
//! the emitter writes it or as clang-format lays it out alike, since it
//! joins each declaration's lines.

/// The public declarations of `source`, each on one line, indented by
/// their nesting.
pub(crate) fn declarations(source: &str) -> Vec<String> {
    let code: Vec<char> = strip(source).chars().collect();
    let mut scanner = Scanner { code: &code, at: 0 };
    let mut out = Vec::new();
    scanner.members(Scope::Namespace, 0, &mut out);
    out
}

/// What encloses a declaration.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Scope {
    Namespace,
    /// A class or struct, and whether its members so far are public.
    Class {
        public: bool,
    },
}

/// How a head ended.
#[derive(Clone, Copy, PartialEq, Eq)]
enum End {
    Semicolon,
    Open,
    Close,
    Eof,
}

struct Scanner<'c> {
    code: &'c [char],
    at: usize,
}

impl Scanner<'_> {
    /// The text up to the next `;`, `{` or `}` outside parentheses and
    /// brackets, and which of them ends it.
    fn head(&mut self) -> (String, End) {
        let mut head = String::new();
        let mut depth = 0_i32;
        while let Some(&c) = self.code.get(self.at) {
            self.at += 1;
            match c {
                '(' | '[' => depth += 1,
                ')' | ']' => depth -= 1,
                '"' | '\'' => {
                    head.push(c);
                    self.literal(c, &mut head);
                    continue;
                }
                ';' if depth == 0 => return (head, End::Semicolon),
                '{' if depth == 0 => return (head, End::Open),
                '}' if depth == 0 => return (head, End::Close),
                _ => {}
            }
            head.push(c);
        }
        (head, End::Eof)
    }

    /// Copies a string or character literal that `quote` opened to `out`.
    fn literal(&mut self, quote: char, out: &mut String) {
        while let Some(&c) = self.code.get(self.at) {
            self.at += 1;
            out.push(c);
            if c == '\\' {
                if let Some(&next) = self.code.get(self.at) {
                    out.push(next);
                    self.at += 1;
                }
            } else if c == quote {
                return;
            }
        }
    }

    /// The text of a body that a `{` opened, up to its `}`.
    fn body(&mut self) -> String {
        let mut text = String::new();
        let mut depth = 1;
        while let Some(&c) = self.code.get(self.at) {
            self.at += 1;
            match c {
                '"' | '\'' => {
                    text.push(c);
                    self.literal(c, &mut text);
                    continue;
                }
                '{' => depth += 1,
                '}' => {
                    depth -= 1;
                    if depth == 0 {
                        return text;
                    }
                }
                _ => {}
            }
            text.push(c);
        }
        text
    }

    /// Skips a `;` that follows, as after a class's or an initializer's
    /// braces.
    fn semicolon(&mut self) -> bool {
        let rest = self.code[self.at..].iter().position(|c| !c.is_whitespace());
        if let Some(offset) = rest
            && self.code[self.at + offset] == ';'
        {
            self.at += offset + 1;
            return true;
        }
        false
    }

    /// The declarations of a scope up to its `}`, at `level`.
    fn members(&mut self, scope: Scope, level: usize, out: &mut Vec<String>) {
        let pad = "  ".repeat(level);
        let mut scope = scope;
        loop {
            let (head, end) = self.head();
            let mut head = normalize(&head);
            // Access specifiers.
            loop {
                let (rest, public) = if let Some(rest) = head.strip_prefix("public:") {
                    (rest, true)
                } else if let Some(rest) = head.strip_prefix("private:").or_else(|| head.strip_prefix("protected:")) {
                    (rest, false)
                } else {
                    break;
                };
                if let Scope::Class { .. } = scope {
                    scope = Scope::Class { public };
                }
                head = rest.trim().to_owned();
            }
            let visible = !matches!(scope, Scope::Class { public: false });
            match end {
                End::Eof | End::Close => return,
                End::Semicolon => {
                    if !head.is_empty() && visible && !qualified(&head) {
                        out.push(format!("{pad}{head};"));
                    }
                }
                End::Open => {
                    let unprefixed = without_template(&head);
                    if let Some(name) = head.strip_prefix("namespace") {
                        let name = name.trim();
                        if name == "detail" || name.ends_with("::detail") {
                            self.body();
                            continue;
                        }
                        out.push(format!("{pad}namespace {name} {{"));
                        self.members(Scope::Namespace, level + 1, out);
                        out.push(format!("{pad}}}"));
                    } else if unprefixed.starts_with("enum") {
                        let body = self.body();
                        self.semicolon();
                        if visible {
                            out.push(format!("{pad}{head} {{"));
                            for value in body.split(',').map(normalize).filter(|value| !value.is_empty()) {
                                out.push(format!("{pad}  {value},"));
                            }
                            out.push(format!("{pad}}};"));
                        }
                    } else if (unprefixed.starts_with("class ") || unprefixed.starts_with("struct "))
                        && !head.contains('(')
                    {
                        let public = unprefixed.starts_with("struct ");
                        if visible {
                            out.push(format!("{pad}{head} {{"));
                            self.members(Scope::Class { public }, level + 1, out);
                            out.push(format!("{pad}}};"));
                        } else {
                            self.members(Scope::Class { public }, level + 1, &mut Vec::new());
                        }
                        self.semicolon();
                    } else {
                        // A function's body, or a variable's initializer.
                        let body = normalize(&self.body());
                        let initialized = self.semicolon();
                        if !visible || qualified(&head) {
                            continue;
                        }
                        if initialized {
                            out.push(format!("{pad}{head}{{{body}}};"));
                        } else {
                            out.push(format!("{pad}{};", without_initializers(&head)));
                        }
                    }
                }
            }
        }
    }
}

/// `source` without comments or preprocessor lines.
fn strip(source: &str) -> String {
    let mut out = String::with_capacity(source.len());
    for line in source.lines() {
        if line.trim_start().starts_with('#') {
            out.push('\n');
            continue;
        }
        let mut chars = line.chars().peekable();
        let mut quote = None;
        while let Some(c) = chars.next() {
            if let Some(q) = quote {
                out.push(c);
                if c == '\\' {
                    if let Some(next) = chars.next() {
                        out.push(next);
                    }
                } else if c == q {
                    quote = None;
                }
                continue;
            }
            if c == '/' && chars.peek() == Some(&'/') {
                break;
            }
            if c == '/' && chars.peek() == Some(&'*') {
                // An inline comment, such as a parameter's name.
                chars.next();
                let mut last = ' ';
                for inner in chars.by_ref() {
                    if last == '*' && inner == '/' {
                        break;
                    }
                    last = inner;
                }
                continue;
            }
            if c == '"' || c == '\'' {
                quote = Some(c);
            }
            out.push(c);
        }
        out.push('\n');
    }
    out
}

/// `text` on one line: whitespace collapsed, none inside parentheses'
/// edges, and none before a comma.
fn normalize(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ").replace("( ", "(").replace(" )", ")").replace(" ,", ",")
}

/// `head` without a leading `template <...>`.
fn without_template(head: &str) -> &str {
    let Some(rest) = head.strip_prefix("template") else { return head };
    let rest = rest.trim_start();
    let mut depth = 0;
    for (index, c) in rest.char_indices() {
        match c {
            '<' => depth += 1,
            '>' => {
                depth -= 1;
                if depth == 0 {
                    return rest[index + 1..].trim_start();
                }
            }
            _ => {}
        }
    }
    head
}

/// Whether `head` declares a member of a class outside it, as an
/// out-of-class definition does: its name before its parameters or its
/// initializer is qualified.
fn qualified(head: &str) -> bool {
    let end = [head.find('('), head.find(" = ")].into_iter().flatten().min().unwrap_or(head.len());
    let declarator = head[..end].trim_end();
    // `operator==` and the like name no scope.
    let name = declarator.rsplit(' ').next().unwrap_or(declarator);
    name.contains("::") && !head.starts_with("friend ") && !head.starts_with("using ")
}

/// A function's head without a constructor's initializer list.
fn without_initializers(head: &str) -> String {
    let mut depth = 0;
    let mut closed = false;
    let chars: Vec<char> = head.chars().collect();
    for (index, &c) in chars.iter().enumerate() {
        match c {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    closed = true;
                }
            }
            ':' if closed
                && depth == 0
                && chars.get(index + 1) != Some(&':')
                && index > 0
                && chars[index - 1] != ':' =>
            {
                return chars[..index].iter().collect::<String>().trim_end().to_owned();
            }
            _ => {}
        }
    }
    head.to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn declarations_leave_out_bodies_docs_and_what_isnt_public() {
        let source = "/// @file\n#include <x>\n\nnamespace mln {\n\n/// A doc.\nenum class Kind : int {\n  /// One.\n  \
                      one = 1,\n  two = A | B,\n};\n\nnamespace detail {\ninline int hidden() { return 1; }\n}  // \
                      namespace detail\n\ntemplate <class T>\nclass Box {\n public:\n  explicit Box(T value)\n      : \
                      value_(value) {}\n  [[nodiscard]] T get(\n    int index\n  ) const noexcept {\n    if (index) { \
                      return value_; }\n    return value_;\n  }\n  static const Box empty;\n\n private:\n  T value_;\n};\n\
                      \nstruct Point {\n  double x{};\n  friend bool operator==(const Point&, const Point&) = \
                      default;\n};\n\ninline constexpr Box<int> Box<int>::empty = make(\"}\");\n\ninline int \
                      Box<int>::get(int index) const noexcept { return 0; }\n\ninline constexpr Adopt adopt{};\n\n}  \
                      // namespace mln\n";
        assert_eq!(
            declarations(source),
            [
                "namespace mln {",
                "  enum class Kind : int {",
                "    one = 1,",
                "    two = A | B,",
                "  };",
                "  template <class T> class Box {",
                "    explicit Box(T value);",
                "    [[nodiscard]] T get(int index) const noexcept;",
                "    static const Box empty;",
                "  };",
                "  struct Point {",
                "    double x{};",
                "    friend bool operator==(const Point&, const Point&) = default;",
                "  };",
                "  inline constexpr Adopt adopt{};",
                "}",
            ]
        );
    }
}
