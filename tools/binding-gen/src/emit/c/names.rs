//! The names that the C emitter makes of the model's C names.

/// The out parameter that a function writes a value to, whose type's
/// receiver is `receiver`.
pub(crate) fn out(receiver: &str) -> String {
    format!("out_{receiver}")
}

/// Text that names type `id` in diagnostics: `log_handler` is
/// `log handler`.
pub(crate) fn words(id: &str) -> String {
    id.replace('_', " ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_derive_from_c_names() {
        assert_eq!(out("session"), "out_session");
        assert_eq!(words("log_handler"), "log handler");
    }
}
