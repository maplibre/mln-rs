/**
 * @file maplibre_native_c/logging.h
 * Log messages from the library.
 */

#ifndef MAPLIBRE_NATIVE_C_LOGGING_H
#define MAPLIBRE_NATIVE_C_LOGGING_H

#include <stdint.h>

#include "base.h"

#ifdef __cplusplus
extern "C" {
#endif

/** The most messages that wait for a mln_log_callback. */
#define MLN_MAX_QUEUED_MESSAGES 1024u

/** The severity of a log message. */
typedef enum mln_log_severity : uint32_t {
  MLN_LOG_SEVERITY_INFO = 1,
  MLN_LOG_SEVERITY_WARNING = 2,
  MLN_LOG_SEVERITY_ERROR = 3,
} mln_log_severity;

/** A bit of mln_log_severity_flags: one mln_log_severity. */
typedef enum mln_log_severity_flag : uint32_t {
  MLN_LOG_SEVERITY_FLAG_INFO = 1U << MLN_LOG_SEVERITY_INFO,
  MLN_LOG_SEVERITY_FLAG_WARNING = 1U << MLN_LOG_SEVERITY_WARNING,
  MLN_LOG_SEVERITY_FLAG_ERROR = 1U << MLN_LOG_SEVERITY_ERROR,
  /** The severities that mln_log_set_callback() logs on a background thread. */
  MLN_LOG_SEVERITY_FLAG_DEFAULT = MLN_LOG_SEVERITY_FLAG_INFO |
    MLN_LOG_SEVERITY_FLAG_WARNING,
  MLN_LOG_SEVERITY_FLAG_ALL = MLN_LOG_SEVERITY_FLAG_INFO |
    MLN_LOG_SEVERITY_FLAG_WARNING | MLN_LOG_SEVERITY_FLAG_ERROR,
} mln_log_severity_flag;

/** A set of mln_log_severity values. */
typedef uint32_t mln_log_severity_flags;

/**
 * Receives a log message, of the MLN_MAX_QUEUED_MESSAGES that wait.
 *
 * Threads:
 * Runs on the thread that logged the message.
 *
 * Lifetimes:
 * `code` and `message` stay valid until the callback returns.
 */
typedef void (*mln_log_callback)(
  void* user_data, mln_log_severity severity, const int64_t* code,
  mln_buffer_view message
);

/** A log handler, for mln_log_set_callback(). */
typedef struct mln_log_handler {
  uint32_t size;
  mln_log_callback callback;
  void* user_data;
  mln_user_data_release release_user_data;
  mln_delivery_queue queue;
  /**
   * The severities that also go to the platform's log; none sends
   * MLN_LOG_SEVERITY_FLAG_ALL nowhere else.
   */
  mln_log_severity_flags platform_severities;
} mln_log_handler;

/**
 * Sends log messages to a handler.
 *
 * Returns:
 * - MLN_STATUS_INVALID_ARGUMENT when mln_log_handler.platform_severities names
 *   unknown bits.
 */
MLN_API mln_status mln_log_set_callback(
  const mln_log_handler* handler, mln_diagnostic* out_diagnostic
) MLN_NOEXCEPT;

/**
 * Stops logging; mln_logging_reset() is this one, and mln_runtime_reset()
 * another.
 */
MLN_API mln_status mln_logging_reset(
  mln_diagnostic* out_diagnostic
) MLN_NOEXCEPT;

/** Sets the least severity that the runtime's maps log. */
MLN_API mln_status mln_runtime_set_log_severity(
  mln_runtime runtime, mln_log_severity severity, mln_diagnostic* out_diagnostic
) MLN_NOEXCEPT;

#ifdef __cplusplus
}
#endif

#endif  // MAPLIBRE_NATIVE_C_LOGGING_H
