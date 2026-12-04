//! The C names of the model's items.
//!
//! Types are `mln_<id>` and constants `MLN_<TYPE>_<VALUE>`. A function is
//! `mln_<owner>_<name>`, or `mln_<name>` without an owner. A flags type of
//! enum `e` is the bit enum `mln_<e>_flag` and the set `mln_<e>_flags`, whose
//! bits are `MLN_<E>_FLAG_<VALUE>`. An options type's presence mask is
//! `mln_<singular>_field` and `mln_<singular>_fields`, whose bits are
//! `MLN_<SINGULAR>_<FIELD>`. A union `u` is `mln_<u>`, holding a
//! `mln_<u>_kind`, whose values are `MLN_<U>_KIND_<VARIANT>`, and a
//! `mln_<u>_data`. A receiver, and a constructor's out
//! handle, take the last word of the owner's id.

use mln_ffi_model::naming::{last_word, singular};
use mln_ffi_model::schema::Function;

/// The C name of type `id`.
pub(crate) fn type_name(id: &str) -> String {
    format!("mln_{id}")
}

/// The C name of a function.
pub(crate) fn function(function: &Function) -> String {
    match &function.owner {
        Some(owner) => format!("mln_{owner}_{}", function.name),
        None => format!("mln_{}", function.name),
    }
}

/// The constant of `value` of the enum or union kind `id`.
pub(crate) fn constant(id: &str, value: &str) -> String {
    format!("MLN_{id}_{value}").to_uppercase()
}

/// The bit enum of a flags type of enum `of`.
pub(crate) fn flag_type(of: &str) -> String {
    format!("mln_{of}_flag")
}

/// The set of a flags type of enum `of`.
pub(crate) fn flags_type(of: &str) -> String {
    format!("mln_{of}_flags")
}

/// The bit of a flags type of enum `of` for its value or constant `name`.
pub(crate) fn flag_constant(of: &str, name: &str) -> String {
    format!("MLN_{of}_FLAG_{name}").to_uppercase()
}

/// The bit enum of the presence mask of options `id`.
pub(crate) fn field_type(id: &str) -> String {
    format!("mln_{}_field", singular(id))
}

/// The presence mask of options `id`.
pub(crate) fn fields_type(id: &str) -> String {
    format!("mln_{}_fields", singular(id))
}

/// The bit of the presence mask of options `id` for its field `field`.
pub(crate) fn field_constant(id: &str, field: &str) -> String {
    format!("MLN_{}_{field}", singular(id)).to_uppercase()
}

/// The kind enum of union `id`.
pub(crate) fn union_kind(id: &str) -> String {
    format!("mln_{id}_kind")
}

/// The constant of `variant` of union `id`'s kind enum.
pub(crate) fn union_constant(id: &str, variant: &str) -> String {
    constant(&format!("{id}_kind"), variant)
}

/// The data union of union `id`.
pub(crate) fn union_data(id: &str) -> String {
    format!("mln_{id}_data")
}

/// The name of a method's receiver, of an object `owner`.
pub(crate) fn receiver(owner: &str) -> &str {
    last_word(owner)
}

/// The out parameter that a function writes a value of type `id` to.
pub(crate) fn out(id: &str) -> String {
    format!("out_{}", last_word(id))
}

/// Text that names type `id` in diagnostics: `log_handler` is
/// `log handler`.
pub(crate) fn words(id: &str) -> String {
    id.replace('_', " ")
}

#[cfg(test)]
mod tests {
    use mln_ffi_model::schema::{Doc, Execution, Role};

    use super::*;

    fn function_named(name: &str, owner: Option<&str>) -> Function {
        Function {
            id: String::new(),
            name: name.to_owned(),
            module: String::new(),
            owner: owner.map(ToOwned::to_owned),
            rust: String::new(),
            role: Role::Free,
            execution: Execution::Immediate,
            params: Vec::new(),
            result: None,
            fallible: false,
            errors: Vec::new(),
            completion_errors: Vec::new(),
            platforms: None,
            doc: Doc::default(),
        }
    }

    #[test]
    fn model_names_become_c_names() {
        let cases = [
            (type_name("log_severity"), "mln_log_severity"),
            (function(&function_named("log_set_callback", None)), "mln_log_set_callback"),
            (function(&function_named("evaluate", Some("style_expression"))), "mln_style_expression_evaluate"),
            (constant("log_event", "http_request"), "MLN_LOG_EVENT_HTTP_REQUEST"),
            (flag_type("log_severity"), "mln_log_severity_flag"),
            (flags_type("log_severity"), "mln_log_severity_flags"),
            (flag_constant("log_severity", "default"), "MLN_LOG_SEVERITY_FLAG_DEFAULT"),
            (field_type("style_expression_options"), "mln_style_expression_option_field"),
            (fields_type("style_expression_inputs"), "mln_style_expression_input_fields"),
            (field_constant("style_expression_options", "registry"), "MLN_STYLE_EXPRESSION_OPTION_REGISTRY"),
            (union_kind("render_target"), "mln_render_target_kind"),
            (union_constant("render_target", "web_canvas"), "MLN_RENDER_TARGET_KIND_WEB_CANVAS"),
            (union_data("render_target"), "mln_render_target_data"),
            (receiver("style_expression").to_owned(), "expression"),
            (out("render_session"), "out_session"),
            (words("log_handler"), "log handler"),
        ];
        for (name, expected) in cases {
            assert_eq!(name, expected);
        }
    }
}
