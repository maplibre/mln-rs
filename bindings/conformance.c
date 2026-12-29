// Exercise the header-only client against the same vectors as the other
// languages. Only the exported transport functions are replaced.
#ifdef NDEBUG
#error "Conformance checks require assertions"
#endif
#include <assert.h>

#include "maplibre_rpc.h"

#define BYTES(s) ((mln_buffer_view){(s), sizeof(s) - 1})

static struct {
  uint32_t opcode;
  uint64_t handle;
  mln_buffer_view request, payload, reply;
  bool asynchronous, graphics, creates, called;
} expected;

static bool equal(mln_buffer_view a, mln_buffer_view b) {
  return a.size == b.size && (!a.size || !memcmp(a.data, b.data, a.size));
}

static void check(
  uint32_t opcode, uint64_t handle, mln_buffer_view request,
  mln_buffer_view payload
) {
  assert(
    !expected.called && opcode == expected.opcode && handle == expected.handle
  );
  assert(equal(request, expected.request) && equal(payload, expected.payload));
  expected.called = true;
}

mln_status mln_call_sync(
  uint32_t opcode, uint64_t handle, mln_buffer_view request,
  mln_buffer_view payload, mln_reply* reply, mln_diagnostic* diagnostic
) {
  check(opcode, handle, request, payload);
  assert(!expected.asynchronous);
  reply->message = (mln_reply_buffer){expected.reply.data, expected.reply.size};
  return MLN_STATUS_OK;
}

mln_status mln_call_async(
  uint32_t opcode, uint64_t handle, mln_buffer_view request,
  mln_buffer_view payload, const mln_render_input* graphics, uint64_t mailbox,
  uint64_t correlation, uint64_t* created, mln_diagnostic* diagnostic
) {
  check(opcode, handle, request, payload);
  assert(expected.asynchronous && mailbox == 42 && correlation == 1);
  assert(
    (graphics != NULL) == expected.graphics &&
    (created != NULL) == expected.creates
  );
  if (created) *created = 43;
  return MLN_STATUS_OK;
}

void mln_reply_free(mln_reply* reply) { *reply = (mln_reply){0}; }

static uint64_t disposed;
mln_status mln_handle_dispose(uint64_t handle, mln_diagnostic* diagnostic) {
  assert(!disposed);
  disposed = handle;
  return MLN_STATUS_OK;
}

static void malformed_replies(mln_rpc_client* client) {
  // Frame handle 205, generation, borrowed sync, no texture info, then junk.
  const mln_buffer_view reply = BYTES("\x01\xcd\x01\x01\x00\x2a\x00\x00\xff");
  for (size_t n = 0; n <= reply.size; ++n) {
    if (n == reply.size - 1) continue;  // The complete reply is valid.
    disposed = 0;
    expected = (typeof(expected)){
      .opcode = MLN_OP_ACQUIRE_FRAME, .handle = 42, .reply = {reply.data, n}
    };
    mln_msg_option_frame_lease frame = {0};
    assert(
      mln_rpc_acquire_frame(client, 42, &frame, NULL) == MLN_STATUS_NATIVE_ERROR
    );
    assert(!frame.present && disposed == (n >= 3 ? 205 : 0));
  }

  disposed = 0;
  // A bare owner also needs cleanup if trailing bytes invalidate the reply.
  expected = (typeof(expected)){
    .opcode = MLN_OP_CREATE_REGISTRY_BUILDER,
    .request = BYTES("\x00"),
    .reply = BYTES("\x4e\x00")
  };
  uint64_t builder = 0;
  assert(
    mln_rpc_create_registry_builder(client, false, &builder, NULL) ==
    MLN_STATUS_NATIVE_ERROR
  );
  assert(!builder && disposed == 78);
}

int main(void) {
  mln_rpc_client client = {0};
#include "cases.inc"
  assert(!disposed);
  malformed_replies(&client);
  mln_rpc_close(&client);
}
