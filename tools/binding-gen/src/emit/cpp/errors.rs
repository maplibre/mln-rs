//! `maplibre_native/errors.hpp`: `Errc`, an error code for each failing
//! status of the C API (`c::Status`), `ErrorCategory`, the conditions that
//! group them by the model's categories, their `std::error_category`s, and
//! the conversions between codes and statuses. It depends on no surface, so
//! the handwritten runtime includes it too.

use std::fmt::Write as _;

use mln_ffi_model::c::Status;
use mln_ffi_model::schema::{ErrorCategory, ErrorKind};

use super::docs::{self, errc};

/// Every category, in the order that `ErrorCategory` declares them.
const CATEGORIES: [ErrorCategory; 6] = [
    ErrorCategory::Argument,
    ErrorCategory::State,
    ErrorCategory::Lookup,
    ErrorCategory::Unsupported,
    ErrorCategory::Cancelled,
    ErrorCategory::Failure,
];

/// A category's enumerator and doc.
fn category(category: ErrorCategory) -> (&'static str, &'static str) {
    match category {
        ErrorCategory::Argument => (
            "argument",
            "The caller passed a value that is wrong whatever the state, or that names something that exists already.",
        ),
        ErrorCategory::State => ("state", "The call doesn't fit the state of what it acts on now."),
        ErrorCategory::Lookup => ("lookup", "Nothing has the given name or ID."),
        ErrorCategory::Unsupported => ("unsupported", "The platform or the build lacks the feature."),
        ErrorCategory::Cancelled => ("cancelled", "The work stopped before it finished."),
        ErrorCategory::Failure => ("failure", "The library or the platform failed, through no fault of the caller."),
    }
}

/// The category of a failing status: a call from the wrong thread doesn't
/// fit the object's state.
fn category_of(status: Status) -> ErrorCategory {
    match status {
        Status::Error(kind) => kind.category(),
        Status::Ok | Status::WrongThread => ErrorCategory::State,
    }
}

/// The `std::errc` that a category's codes also compare equal to, where the
/// standard library has one that means the category.
fn std_errc(category: ErrorCategory) -> Option<&'static str> {
    match category {
        ErrorCategory::Argument => Some("invalid_argument"),
        ErrorCategory::Unsupported => Some("not_supported"),
        ErrorCategory::Cancelled => Some("operation_canceled"),
        ErrorCategory::State | ErrorCategory::Lookup | ErrorCategory::Failure => None,
    }
}

/// The generated `maplibre_native/errors.hpp`.
pub(crate) fn header() -> String {
    let failing = || Status::ALL.into_iter().filter(|status| *status != Status::Ok);
    let mut out = String::from(HEADER);
    out.push_str(
        "\n/// The code of an error of the library's, one for each failing `mln_status`.\n///\n/// A code compares \
         equal to the `ErrorCategory` of its kind, and to the\n/// `std::errc` that means the same, where the standard \
         library has one.\nenum class Errc : std::int32_t {\n",
    );
    for status in failing() {
        let mut doc = status.summary().to_owned();
        if status == Status::Error(ErrorKind::Failed) {
            doc.push_str(" A status that this binding doesn't know is this error too.");
        }
        out.push_str(&docs::plain(&doc, 2));
        let _ = writeln!(out, "  {} = {},", errc(status), status.constant());
    }
    out.push_str(
        "};\n\n/// The groups of error codes, which `std::error_code`s of `Errc` compare\n/// equal to: \
         `error.code() == mln::ErrorCategory::state` holds for every\n/// error of a state.\nenum class \
         ErrorCategory : std::int32_t {\n",
    );
    for (index, value) in CATEGORIES.into_iter().enumerate() {
        let (name, doc) = category(value);
        out.push_str(&docs::plain(doc, 2));
        let _ = writeln!(out, "  {name} = {},", index + 1);
    }
    out.push_str("};\n\n}  // namespace mln\n\n");
    out.push_str(
        "template <>\nstruct std::is_error_code_enum<mln::Errc> : std::true_type {};\n\ntemplate <>\nstruct \
         std::is_error_condition_enum<mln::ErrorCategory> : std::true_type {};\n\nnamespace mln {\n\n",
    );
    out.push_str("namespace detail {\n\n/// The category of `code`.\nconstexpr ErrorCategory category_of(Errc code) noexcept {\n  switch (code) {\n");
    // The codes of a category, grouped as cases of one branch.
    for value in CATEGORIES {
        let codes: Vec<Status> = failing().filter(|status| category_of(*status) == value).collect();
        if codes.is_empty() {
            continue;
        }
        for status in codes {
            let _ = writeln!(out, "    case Errc::{}:", errc(status));
        }
        let _ = writeln!(out, "      return ErrorCategory::{};", category(value).0);
    }
    out.push_str("  }\n  return ErrorCategory::failure;\n}\n\n");
    out.push_str(
        "/// The category of the codes of `Errc`.\nclass ErrcCategory final : public std::error_category {\n public:\n  \
         [[nodiscard]] const char* name() const noexcept override { return \"mln\"; }\n\n  [[nodiscard]] std::string \
         message(int value) const override {\n    switch (static_cast<Errc>(value)) {\n",
    );
    for status in failing() {
        let _ = writeln!(
            out,
            "      case Errc::{}:\n        return \"{}\";",
            errc(status),
            status.summary().replace('"', "\\\"")
        );
    }
    out.push_str(
        "    }\n    return \"An error that this binding doesn't know.\";\n  }\n\n  [[nodiscard]] bool equivalent(\n    \
         int value, const std::error_condition& condition\n  ) const noexcept override;\n};\n\n/// The category \
         of the conditions of `ErrorCategory`.\nclass ConditionCategory final : public std::error_category {\n \
         public:\n  [[nodiscard]] const char* name() const noexcept override {\n    return \"mln.category\";\n  }\n\n  \
         [[nodiscard]] std::string message(int value) const override {\n    switch (static_cast<ErrorCategory>(value)) \
         {\n",
    );
    for value in CATEGORIES {
        let (name, doc) = category(value);
        let _ = writeln!(out, "      case ErrorCategory::{name}:\n        return \"{doc}\";");
    }
    out.push_str("    }\n    return \"A category that this binding doesn't know.\";\n  }\n};\n\n");
    out.push_str(
        "/// The code of a failing `status`: `Errc::failed` for a status that this\n/// binding doesn't know.\nconstexpr \
         Errc errc_of(mln_status status) noexcept {\n  switch (status) {\n",
    );
    for status in failing() {
        let _ = writeln!(out, "    case {}:\n      return Errc::{};", status.constant(), errc(status));
    }
    out.push_str(
        "    default:\n      return Errc::failed;\n  }\n}\n\n/// The code of `status`, or none for `MLN_STATUS_OK`.\n\
         constexpr std::optional<Errc> optional_errc(mln_status status) noexcept {\n  if (status == MLN_STATUS_OK) \
         return std::nullopt;\n  return errc_of(status);\n}\n\n/// The status of `code`.\nconstexpr mln_status \
         status_of(Errc code) noexcept {\n  return static_cast<mln_status>(code);\n}\n\n/// The status of `code`, or \
         `MLN_STATUS_OK` for none.\nconstexpr mln_status status_of(std::optional<Errc> code) noexcept {\n  return \
         code ? status_of(*code) : MLN_STATUS_OK;\n}\n\n}  // namespace detail\n\n",
    );
    out.push_str(
        "/// The `std::error_category` of the codes of `Errc`.\ninline const std::error_category& errc_category() \
         noexcept {\n  static const detail::ErrcCategory category;\n  return category;\n}\n\n/// The \
         `std::error_category` of the conditions of `ErrorCategory`.\ninline const std::error_category& \
         error_category_category() noexcept {\n  static const detail::ConditionCategory category;\n  return \
         category;\n}\n\n/// The `std::error_code` of `code`.\ninline std::error_code make_error_code(Errc code) \
         noexcept {\n  return {static_cast<int>(code), errc_category()};\n}\n\n/// The `std::error_condition` of \
         `category`.\ninline std::error_condition make_error_condition(ErrorCategory category) noexcept {\n  return \
         {static_cast<int>(category), error_category_category()};\n}\n\n",
    );
    out.push_str(
        "namespace detail {\n\n/// A code matches the condition of its category, and the `std::errc` that\n/// means \
         the same.\ninline bool ErrcCategory::equivalent(\n  int value, const std::error_condition& condition\n) const \
         noexcept {\n  const ErrorCategory category = category_of(static_cast<Errc>(value));\n  if \
         (condition.category() == error_category_category()) {\n    return condition.value() == \
         static_cast<int>(category);\n  }\n  switch (category) {\n",
    );
    for value in CATEGORIES {
        let (name, _) = category(value);
        match std_errc(value) {
            Some(std) => {
                let _ = writeln!(out, "    case ErrorCategory::{name}:\n      return condition == std::errc::{std};");
            }
            None => {
                let _ = writeln!(out, "    case ErrorCategory::{name}:");
            }
        }
    }
    out.push_str(
        "      break;\n  }\n  return default_error_condition(value) == condition;\n}\n\n}  // namespace detail\n\n}  \
         // namespace mln\n\n#endif  // MAPLIBRE_NATIVE_ERRORS_HPP\n",
    );
    out
}

const HEADER: &str = "/// @file
/// The errors of the C++ binding of mln-rs's C API: a code for each failing
/// status, and the categories that group them. The binding's runtime,
/// `maplibre_native/support.hpp`, includes it.
///
/// Generated from mln-rs's binding model by `binding-gen emit cpp`; don't edit
/// it.

#ifndef MAPLIBRE_NATIVE_ERRORS_HPP
#define MAPLIBRE_NATIVE_ERRORS_HPP

#include <cstdint>
#include <optional>
#include <string>
#include <system_error>
#include <type_traits>

#include <maplibre_native_c/base.h>

namespace mln {
";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_failing_status_has_a_code_and_a_category() {
        let header = header();
        for status in Status::ALL.into_iter().filter(|status| *status != Status::Ok) {
            assert!(header.contains(&format!("  {} = {},", errc(status), status.constant())), "{status:?}");
        }
        for value in CATEGORIES {
            assert!(header.contains(&format!("  {} = ", category(value).0)));
        }
        assert_eq!(category_of(Status::WrongThread), ErrorCategory::State);
    }
}
