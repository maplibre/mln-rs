/// @file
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

/// The code of an error of the library's, one for each failing `mln_status`.
///
/// A code compares equal to the `ErrorCategory` of its kind, and to the
/// `std::errc` that means the same, where the standard library has one.
enum class Errc : std::int32_t {
  /// An argument is invalid, such as malformed JSON or a value out of range.
  invalid_argument = MLN_STATUS_INVALID_ARGUMENT,
  /// The call doesn't fit the current state, such as adding a layer to a style
  /// that hasn't loaded.
  invalid_state = MLN_STATUS_INVALID_STATE,
  /// The call came from a thread that can't make it.
  wrong_thread = MLN_STATUS_WRONG_THREAD,
  /// The platform, the build or the render target lacks the feature.
  unsupported = MLN_STATUS_UNSUPPORTED,
  /// The library or the platform hit an error, such as a malformed tile or a
  /// failed graphics driver call. A status that this binding doesn't know is
  /// this error too.
  failed = MLN_STATUS_NATIVE_ERROR,
  /// The work stopped before it finished, such as when its owner went away.
  cancelled = MLN_STATUS_CANCELLED,
  /// Another call is still using the same object.
  busy = MLN_STATUS_BUSY,
  /// The render target can't be drawn to anymore.
  target_lost = MLN_STATUS_TARGET_LOST,
  /// Nothing has the given ID.
  not_found = MLN_STATUS_NOT_FOUND,
  /// Something already has the given ID.
  already_exists = MLN_STATUS_ALREADY_EXISTS,
};

/// The groups of error codes, which `std::error_code`s of `Errc` compare
/// equal to: `error.code() == mln::ErrorCategory::state` holds for every
/// error of a state.
enum class ErrorCategory : std::int32_t {
  /// The caller passed a value that is wrong whatever the state, or that names
  /// something that exists already.
  argument = 1,
  /// The call doesn't fit the state of what it acts on now.
  state = 2,
  /// Nothing has the given name or ID.
  lookup = 3,
  /// The platform or the build lacks the feature.
  unsupported = 4,
  /// The work stopped before it finished.
  cancelled = 5,
  /// The library or the platform failed, through no fault of the caller.
  failure = 6,
};

}  // namespace mln

template <>
struct std::is_error_code_enum<mln::Errc> : std::true_type {};

template <>
struct std::is_error_condition_enum<mln::ErrorCategory> : std::true_type {};

namespace mln {

namespace detail {

/// The category of `code`.
constexpr ErrorCategory category_of(Errc code) noexcept {
  switch (code) {
    case Errc::invalid_argument:
    case Errc::already_exists:
      return ErrorCategory::argument;
    case Errc::invalid_state:
    case Errc::wrong_thread:
    case Errc::busy:
      return ErrorCategory::state;
    case Errc::not_found:
      return ErrorCategory::lookup;
    case Errc::unsupported:
      return ErrorCategory::unsupported;
    case Errc::cancelled:
      return ErrorCategory::cancelled;
    case Errc::failed:
    case Errc::target_lost:
      return ErrorCategory::failure;
  }
  return ErrorCategory::failure;
}

/// The category of the codes of `Errc`.
class ErrcCategory final : public std::error_category {
 public:
  [[nodiscard]] const char* name() const noexcept override { return "mln"; }

  [[nodiscard]] std::string message(int value) const override {
    switch (static_cast<Errc>(value)) {
      case Errc::invalid_argument:
        return "An argument is invalid, such as malformed JSON or a value out "
               "of range.";
      case Errc::invalid_state:
        return "The call doesn't fit the current state, such as adding a layer "
               "to a style that hasn't loaded.";
      case Errc::wrong_thread:
        return "The call came from a thread that can't make it.";
      case Errc::unsupported:
        return "The platform, the build or the render target lacks the "
               "feature.";
      case Errc::failed:
        return "The library or the platform hit an error, such as a malformed "
               "tile or a failed graphics driver call.";
      case Errc::cancelled:
        return "The work stopped before it finished, such as when its owner "
               "went away.";
      case Errc::busy:
        return "Another call is still using the same object.";
      case Errc::target_lost:
        return "The render target can't be drawn to anymore.";
      case Errc::not_found:
        return "Nothing has the given ID.";
      case Errc::already_exists:
        return "Something already has the given ID.";
    }
    return "An error that this binding doesn't know.";
  }

  [[nodiscard]] bool equivalent(
    int value, const std::error_condition& condition
  ) const noexcept override;
};

/// The category of the conditions of `ErrorCategory`.
class ConditionCategory final : public std::error_category {
 public:
  [[nodiscard]] const char* name() const noexcept override {
    return "mln.category";
  }

  [[nodiscard]] std::string message(int value) const override {
    switch (static_cast<ErrorCategory>(value)) {
      case ErrorCategory::argument:
        return "The caller passed a value that is wrong whatever the state, or "
               "that names something that exists already.";
      case ErrorCategory::state:
        return "The call doesn't fit the state of what it acts on now.";
      case ErrorCategory::lookup:
        return "Nothing has the given name or ID.";
      case ErrorCategory::unsupported:
        return "The platform or the build lacks the feature.";
      case ErrorCategory::cancelled:
        return "The work stopped before it finished.";
      case ErrorCategory::failure:
        return "The library or the platform failed, through no fault of the "
               "caller.";
    }
    return "A category that this binding doesn't know.";
  }
};

/// The code of a failing `status`: `Errc::failed` for a status that this
/// binding doesn't know.
constexpr Errc errc_of(mln_status status) noexcept {
  switch (status) {
    case MLN_STATUS_INVALID_ARGUMENT:
      return Errc::invalid_argument;
    case MLN_STATUS_INVALID_STATE:
      return Errc::invalid_state;
    case MLN_STATUS_WRONG_THREAD:
      return Errc::wrong_thread;
    case MLN_STATUS_UNSUPPORTED:
      return Errc::unsupported;
    case MLN_STATUS_NATIVE_ERROR:
      return Errc::failed;
    case MLN_STATUS_CANCELLED:
      return Errc::cancelled;
    case MLN_STATUS_BUSY:
      return Errc::busy;
    case MLN_STATUS_TARGET_LOST:
      return Errc::target_lost;
    case MLN_STATUS_NOT_FOUND:
      return Errc::not_found;
    case MLN_STATUS_ALREADY_EXISTS:
      return Errc::already_exists;
    default:
      return Errc::failed;
  }
}

/// The code of `status`, or none for `MLN_STATUS_OK`.
constexpr std::optional<Errc> optional_errc(mln_status status) noexcept {
  if (status == MLN_STATUS_OK) return std::nullopt;
  return errc_of(status);
}

/// The status of `code`.
constexpr mln_status status_of(Errc code) noexcept {
  return static_cast<mln_status>(code);
}

/// The status of `code`, or `MLN_STATUS_OK` for none.
constexpr mln_status status_of(std::optional<Errc> code) noexcept {
  return code ? status_of(*code) : MLN_STATUS_OK;
}

}  // namespace detail

/// The `std::error_category` of the codes of `Errc`.
inline const std::error_category& errc_category() noexcept {
  static const detail::ErrcCategory category;
  return category;
}

/// The `std::error_category` of the conditions of `ErrorCategory`.
inline const std::error_category& error_category_category() noexcept {
  static const detail::ConditionCategory category;
  return category;
}

/// The `std::error_code` of `code`.
inline std::error_code make_error_code(Errc code) noexcept {
  return {static_cast<int>(code), errc_category()};
}

/// The `std::error_condition` of `category`.
inline std::error_condition make_error_condition(
  ErrorCategory category
) noexcept {
  return {static_cast<int>(category), error_category_category()};
}

namespace detail {

/// A code matches the condition of its category, and the `std::errc` that
/// means the same.
inline bool ErrcCategory::equivalent(
  int value, const std::error_condition& condition
) const noexcept {
  const ErrorCategory category = category_of(static_cast<Errc>(value));
  if (condition.category() == error_category_category()) {
    return condition.value() == static_cast<int>(category);
  }
  switch (category) {
    case ErrorCategory::argument:
      return condition == std::errc::invalid_argument;
    case ErrorCategory::state:
    case ErrorCategory::lookup:
    case ErrorCategory::unsupported:
      return condition == std::errc::not_supported;
    case ErrorCategory::cancelled:
      return condition == std::errc::operation_canceled;
    case ErrorCategory::failure:
      break;
  }
  return default_error_condition(value) == condition;
}

}  // namespace detail

}  // namespace mln

#endif  // MAPLIBRE_NATIVE_ERRORS_HPP
