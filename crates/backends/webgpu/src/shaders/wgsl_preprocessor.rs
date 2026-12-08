//! The `#ifdef`, `#ifndef`, `#else` and `#endif` blocks of the WGSL
//! sources, kept or dropped by the shader's defines.

#[cfg(test)]
use mln_gfx::util_hash::HashMap;

/// Whether `b` is ASCII white space, vertical tab included.
pub(crate) fn is_space(b: u8) -> bool {
    b == b' ' || (9..=13).contains(&b)
}

/// Parses a `#<kw> [arg]` directive line using pure ASCII byte scans.
#[inline(never)]
fn parse_directive(b: &[u8]) -> Option<(&[u8], &[u8])> {
    let mut i = 0;
    while i < b.len() && is_space(b[i]) {
        i += 1;
    }
    if i >= b.len() || b[i] != b'#' {
        return None;
    }
    i += 1;
    while i < b.len() && is_space(b[i]) {
        i += 1;
    }
    let kw_start = i;
    while i < b.len() && !is_space(b[i]) {
        i += 1;
    }
    let kw = &b[kw_start..i];
    while i < b.len() && (b[i] == b' ' || b[i] == b'\t') {
        i += 1;
    }
    let arg_start = i;
    while i < b.len() && !is_space(b[i]) {
        i += 1;
    }
    Some((kw, &b[arg_start..i]))
}

const FLAG_PARENT_ACTIVE: u8 = 1;
const FLAG_CONDITION: u8 = 2;
const FLAG_ELSE_SEEN: u8 = 4;

/// Strips `#ifdef`/`#ifndef`/`#else`/`#endif` blocks across concatenated
/// `chunks` according to `defines` (plus `stage_define`).
#[must_use]
#[inline(never)]
pub(crate) fn preprocess_wgsl_chunks(chunks: &[&str], defines: &[&[u8]], stage_define: &[u8]) -> String {
    let mut total_len = 0usize;
    for &c in chunks {
        total_len += c.len();
    }
    let mut output = String::with_capacity(total_len);
    let mut stack = [0u8; 32];
    let mut depth = 0usize;
    let mut current_active = true;

    for &chunk in chunks {
        for line in chunk.split_terminator('\n') {
            if let Some((kw, arg)) = parse_directive(line.as_bytes()) {
                match kw {
                    b"ifdef" | b"ifndef" => {
                        let defined = arg == stage_define || defines.contains(&arg);
                        let condition = if kw == b"ifdef" { defined } else { !defined };
                        if depth < stack.len() {
                            stack[depth] = u8::from(current_active) | (u8::from(condition) << 1);
                        }
                        depth += 1;
                        current_active = current_active && condition;
                        continue;
                    }
                    b"else" => {
                        if depth > 0 && depth <= stack.len() {
                            let frame = &mut stack[depth - 1];
                            if *frame & FLAG_ELSE_SEEN != 0 {
                                current_active = false;
                            } else {
                                *frame |= FLAG_ELSE_SEEN;
                                current_active = (*frame & FLAG_PARENT_ACTIVE != 0) && (*frame & FLAG_CONDITION == 0);
                            }
                        }
                        continue;
                    }
                    b"endif" => {
                        if depth > 0 {
                            depth -= 1;
                            if depth < stack.len() {
                                current_active = stack[depth] & FLAG_PARENT_ACTIVE != 0;
                            }
                        }
                        continue;
                    }
                    _ => {}
                }
            }
            if current_active {
                output.push_str(line);
                output.push('\n');
            }
        }
    }
    output
}

#[cfg(test)]
#[must_use]
pub(crate) fn preprocess_wgsl(source: &str, defines: &HashMap<String, bool>) -> String {
    let keys: Vec<&[u8]> = defines.keys().map(String::as_bytes).collect();
    preprocess_wgsl_chunks(&[source], &keys, b"")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each case: the source, its defines, and the lines kept.
    #[test]
    fn blocks_keep_their_lines_by_the_defines() {
        let cases: &[(&str, &[&str], &str)] = &[
            ("", &[], ""),
            ("a\nb", &[], "a\nb\n"),
            ("a\n#ifdef A\nb\n#endif\nc\n", &["A"], "a\nb\nc\n"),
            ("a\n#ifdef A\nb\n#endif\nc\n", &[], "a\nc\n"),
            ("a\n#ifndef A\nb\n#endif\nc\n", &[], "a\nb\nc\n"),
            ("a\n#ifndef A\nb\n#endif\nc\n", &["A"], "a\nc\n"),
            ("#ifdef A\na\n#else\nnot_a\n#endif\n", &["A"], "a\n"),
            ("#ifdef A\na\n#else\nnot_a\n#endif\n", &[], "not_a\n"),
            // A second `#else` ends the block's kept lines.
            ("#ifdef A\na\n#else\nnot_a\n#else\nagain\n#endif\n", &[], "not_a\n"),
            ("#ifdef A\na\n#ifdef B\nb\n#else\nnot_b\n#endif\na2\n#endif\nc\n", &["A", "B"], "a\nb\na2\nc\n"),
            ("#ifdef A\na\n#ifdef B\nb\n#else\nnot_b\n#endif\na2\n#endif\nc\n", &["A"], "a\nnot_b\na2\nc\n"),
            // An inner `#else` stays dropped inside a dropped block.
            ("#ifdef A\na\n#ifdef B\nb\n#else\nnot_b\n#endif\na2\n#endif\nc\n", &["B"], "c\n"),
            // White space around the `#`, the directive and its argument.
            ("  #  ifdef\tA  \na\n\t#endif\n", &["A"], "a\n"),
            // Only the first word names the define.
            ("#ifdef A B\na\n#endif\n", &["A"], "a\n"),
            // A directive is a whole word, and only at the start of a line.
            ("#ifdefA\n// #ifdef A\n#endif\n", &[], "#ifdefA\n// #ifdef A\n"),
            // An `#else` or `#endif` outside a block is dropped.
            ("a\n#endif\n#else\nb\n", &[], "a\nb\n"),
        ];
        for &(source, keys, kept) in cases {
            let defines = keys.iter().map(|key| ((*key).to_owned(), true)).collect();
            assert_eq!(preprocess_wgsl(source, &defines), kept, "{source:?} with {keys:?}");
        }
    }
}
