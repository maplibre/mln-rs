//! The names that the model and its emitters derive from Rust names.

/// `name` in snake case, from `CamelCase`, `SCREAMING_SNAKE` or `snake`:
/// `LogSeverity` is `log_severity`, `HTTPRequest` is `http_request` and
/// `DEFAULT` is `default`.
#[must_use]
pub fn snake(name: &str) -> String {
    let chars: Vec<char> = name.chars().collect();
    let mut out = String::with_capacity(name.len() + 4);
    for (i, &c) in chars.iter().enumerate() {
        if c.is_uppercase() {
            let previous = i.checked_sub(1).map(|i| chars[i]);
            let next = chars.get(i + 1);
            let starts_word = previous.is_some_and(|p| {
                p.is_lowercase() || p.is_ascii_digit() || (p.is_uppercase() && next.is_some_and(|n| n.is_lowercase()))
            });
            if starts_word && !out.ends_with('_') {
                out.push('_');
            }
            out.extend(c.to_lowercase());
        } else {
            out.push(c);
        }
    }
    out
}

/// `name` in upper snake case: `log_severity` is `LOG_SEVERITY`.
#[must_use]
pub fn upper(name: &str) -> String {
    snake(name).to_uppercase()
}

/// `name` without a trailing `s`: `options` is `option`, `inputs` is `input`.
#[must_use]
pub fn singular(name: &str) -> &str {
    name.strip_suffix('s').unwrap_or(name)
}

/// The last word of a snake case name: `style_expression` is `expression`.
#[must_use]
pub fn last_word(name: &str) -> &str {
    name.rsplit('_').next().unwrap_or(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rust_names_become_snake_case() {
        let cases = [
            ("LogSeverity", "log_severity"),
            ("LogSeverities", "log_severities"),
            ("HttpRequest", "http_request"),
            ("HTTPRequest", "http_request"),
            ("D3d12Texture", "d3d12_texture"),
            ("DEFAULT", "default"),
            ("DROP_OLDEST", "drop_oldest"),
            ("set_callback", "set_callback"),
            ("Info", "info"),
        ];
        for (rust, expected) in cases {
            assert_eq!(snake(rust), expected, "{rust}");
        }
    }

    #[test]
    fn names_derive_their_forms() {
        assert_eq!(upper("LogSeverity"), "LOG_SEVERITY");
        assert_eq!(singular("style_expression_options"), "style_expression_option");
        assert_eq!(singular("camera"), "camera");
        assert_eq!(last_word("style_expression"), "expression");
        assert_eq!(last_word("runtime"), "runtime");
    }
}
