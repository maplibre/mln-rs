/**
 * @file maplibre_native_c/rpc.h
 * Application calls. The binding schema defines the opcodes and message types.
 */
#ifndef MAPLIBRE_NATIVE_C_RPC_H
#define MAPLIBRE_NATIVE_C_RPC_H

#include "base.h"
#include "render_target.h"
#include "wake.h"

#ifdef __cplusplus
extern "C" {
#endif

/** Library-owned storage. Only the first length bytes are readable. */
typedef struct mln_reply_buffer {
  const uint8_t* data;
  size_t length;
  size_t capacity;
} mln_reply_buffer;

/**
 * Initialize to zero. A reply is owned by one caller, who may reuse it across
 * calls and must free it once finished. Do not copy it or modify its fields.
 */
typedef struct mln_reply {
  mln_reply_buffer message;
  mln_reply_buffer payload;
} mln_reply;

/**
 * Borrows request and payload for this call. They must not alias reply or its
 * storage. The handle is zero for global operations. On success, reply holds
 * one wire value and any separate bulk bytes until the next call or free.
 * A failed call reports its error in out_diagnostic. Ignore the reply then.
 */
MLN_API mln_status mln_call_sync(
  uint32_t opcode, uint64_t handle, mln_buffer_view request,
  mln_buffer_view payload, mln_reply* reply, mln_diagnostic* out_diagnostic
) MLN_NOEXCEPT;

/**
 * A mailbox owns its queued replies. Dispose it with mln_handle_dispose to
 * discard unread and outstanding replies, fail unread host requests and
 * release the wake registration.
 * Initialize *out_mailbox to zero. The optional wake must have no delivery
 * queue. It runs on the publishing thread when an empty mailbox becomes
 * readable, possibly during submission.
 */
MLN_API mln_status mln_mailbox_create(
  const mln_wake* wake, uint64_t* out_mailbox, mln_diagnostic* out_diagnostic
) MLN_NOEXCEPT;

/**
 * Borrows the same inputs as mln_call_sync. Pass graphics only when the
 * schema requires it. Native pointers never travel in either byte buffer.
 * Choose a nonzero correlation unique in this mailbox until drained.
 * A rejected call has no reply.
 * An accepted call publishes exactly one terminal reply unless the mailbox
 * closes. Cancellation competes with completion and cannot undo a command.
 * A command may pass zero for both mailbox and correlation to forgo a reply.
 * Failures of accepted commands without a reply are logged. Queries and
 * operations always require a mailbox. For operations that create a handle,
 * out_handle must point to a writable uint64_t. The caller owns it on
 * successful submission, independently of reply delivery. Pass null for other
 * operations.
 */
MLN_API mln_status mln_call_async(
  uint32_t opcode, uint64_t handle, mln_buffer_view request,
  mln_buffer_view payload, const mln_render_input* graphics, uint64_t mailbox,
  uint64_t correlation, uint64_t* out_handle, mln_diagnostic* out_diagnostic
) MLN_NOEXCEPT;

/**
 * Take all messages ready at this instant in publication order. Use one
 * consumer per mailbox. The reply holds a wire sequence of envelopes, empty
 * when there is no work. Opcode and correlation zero identify a Notice.
 * A successful drain transfers each request handle to the caller, who
 * must answer or dispose of it even if the mailbox closes.
 * Each envelope names its share of the payload in
 * bytes. These ranges are consecutive, in envelope order, with no padding.
 * The ownership rules of mln_call_sync apply.
 */
MLN_API mln_status mln_mailbox_drain(
  uint64_t mailbox, mln_reply* reply, mln_diagnostic* out_diagnostic
) MLN_NOEXCEPT;

/** Releases both buffers and zeros the reply. Freeing null does nothing. */
MLN_API void mln_reply_free(mln_reply* reply) MLN_NOEXCEPT;

#ifdef __cplusplus
}
#endif

#endif  // MAPLIBRE_NATIVE_C_RPC_H
