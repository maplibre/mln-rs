
#include <stdatomic.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>

#include "resources.h"

#include "env.h"
#include "status.h"
#include "unity.h"
#include "wait.h"

int64_t mln_test_now_unix_ms(void) {
  struct timespec now = {0};
  (void)timespec_get(&now, TIME_UTC);
  return (int64_t)now.tv_sec * 1000 + now.tv_nsec / 1000000;
}

mln_runtime mln_test_create_caching_runtime(void) {
  mln_runtime runtime = mln_test_create_runtime();
  MLN_TEST_RPC_OK(mln_rpc_set_maximum_ambient_cache_size(
    &rpc.client, runtime, 64 * 1024 * 1024, rpc.mailbox, 1, MLN_TEST_DIAGNOSTIC
  ));
  return runtime;
}

void mln_test_host_drain(
  mln_test_host* host, mln_test_host_visit visit, void* context
) {
  mln_reply batch = {0};
  MLN_TEST_OK(mln_mailbox_drain(host->mailbox, &batch, NULL));
  mln_wire_reader reader = {batch.message.data, batch.message.length};
  mln_wire_reader payload = {batch.payload.data, batch.payload.length};
  uint64_t count;
  TEST_ASSERT_TRUE(mln_wire_read_u64(&reader, &count));
  for (uint64_t i = 0; i < count; ++i) {
    mln_msg_envelope envelope;
    TEST_ASSERT_TRUE(mln_wire_read_envelope(&reader, &envelope));
    MLN_TEST_OK(envelope.status);
    mln_buffer_view bulk;
    TEST_ASSERT_TRUE(
      mln_wire_take_payload(&payload, envelope.payload_size, &bulk)
    );
    if (envelope.correlation) {
      TEST_ASSERT_EQUAL_UINT64(1, envelope.correlation);
      mln_test_flag_set(&host->ready);
    } else {
      mln_wire_reader body = {envelope.message.data, envelope.message.size};
      mln_view_notice notice;
      TEST_ASSERT_TRUE(mln_wire_read_notice(&body, &notice));
      TEST_ASSERT_EQUAL_size_t(0, body.length);
      visit(context, &notice, bulk);
    }
  }
  TEST_ASSERT_EQUAL_size_t(0, reader.length);
  TEST_ASSERT_EQUAL_size_t(0, payload.length);
  mln_reply_free(&batch);
}

static void host_wake(void* data) {
  mln_test_host* host = data;
  atomic_fetch_add(&host->wakes, 1);
  if (host->visit) mln_test_host_drain(host, host->visit, host->context);
  mln_test_pulse();
}

static void host_released(void* data) {
  mln_test_host* host = data;
  mln_test_flag_set(&host->released);
}

void mln_test_host_open(
  mln_test_host* host, mln_test_host_visit visit, void* context
) {
  host->mailbox = MLN_HANDLE_NULL;
  atomic_init(&host->wakes, 0);
  atomic_init(&host->released, false);
  atomic_init(&host->ready, false);
  host->visit = visit;
  host->context = context;
  const mln_wake wake = {
    .callback = host_wake, .user_data = host, .release_user_data = host_released
  };
  MLN_TEST_OK(mln_mailbox_create(&wake, &host->mailbox, NULL));
}

void mln_test_host_wait(mln_test_host* host) {
  if (host->visit) {
    TEST_ASSERT_TRUE(mln_test_wait_for_flag(&host->ready));
  } else {
    mln_test_rpc rpc = {.mailbox = host->mailbox};
    mln_test_rpc_wait(&rpc);
    MLN_TEST_OK(rpc.reply.status);
    mln_rpc_close(&rpc.client);
  }
}

void mln_test_host_close(mln_test_host* host) {
  MLN_TEST_OK(mln_handle_dispose(host->mailbox, NULL));
  TEST_ASSERT_TRUE(mln_test_wait_for_flag(&host->released));
}

mln_status mln_test_register_tiles(
  mln_test_host* host, mln_registry_builder builder, mln_msg_tile_source input
) {
  atomic_store(&host->ready, false);
  mln_rpc_client client = {0};
  const mln_status status = mln_rpc_register_tile_source(
    &client, builder, input, host->mailbox, 1, MLN_TEST_DIAGNOSTIC
  );
  mln_rpc_close(&client);
  if (status == MLN_STATUS_OK) mln_test_host_wait(host);
  return status;
}

const mln_msg_tile_fetch* mln_test_tile_fetch(
  const mln_view_notice* notice, uint64_t* handle
) {
  if (notice->kind != MLN_NOTICE_TILE_REQUEST) return NULL;
  *handle = notice->data.tile_request_value.request;
  return &notice->data.tile_request_value.input;
}

mln_status mln_test_answer_tile(
  uint64_t handle, mln_msg_tile_answer answer, mln_buffer_view data
) {
  mln_rpc_client client = {0};
  const mln_status status =
    mln_rpc_answer_tile(&client, handle, answer, data, NULL);
  mln_rpc_close(&client);
  return status;
}

mln_status mln_test_tile_data(
  uint64_t handle, uint32_t kind, mln_buffer_view data
) {
  return mln_test_answer_tile(
    handle, (mln_msg_tile_answer){.outcome.kind = kind}, data
  );
}

void mln_test_enable_provider(
  mln_runtime runtime, mln_test_host* host, mln_msg_resource_provider config
) {
  const mln_msg_option_resource_provider input = {true, config};
  MLN_TEST_RPC_DISCARD(mln_rpc_set_resource_provider(
    &client, runtime, input, host->mailbox, 1, NULL
  ));
  mln_test_host_wait(host);
}

void mln_test_clear_provider(mln_runtime runtime) {
  MLN_TEST_RPC_OK(mln_rpc_set_resource_provider(
    &rpc.client, runtime, (mln_msg_option_resource_provider){0}, rpc.mailbox, 1,
    NULL
  ));
}

void mln_test_serve(
  mln_runtime runtime, mln_test_host* host, mln_test_host_visit visit,
  void* context
) {
  mln_test_host_open(host, visit, context);
  mln_test_enable_provider(runtime, host, (mln_msg_resource_provider){0});
}

const mln_msg_resource_request* mln_test_resource(
  const mln_view_notice* notice, uint64_t* handle
) {
  if (notice->kind != MLN_NOTICE_RESOURCE_REQUEST) return NULL;
  *handle = notice->data.resource_request_value.request;
  return &notice->data.resource_request_value.input;
}

void mln_test_enable_transform(mln_runtime runtime, mln_test_host* host) {
  MLN_TEST_RPC_DISCARD(mln_rpc_set_resource_transform(
    &client, runtime, true, host->mailbox, 1, NULL
  ));
  mln_test_host_wait(host);
}

void mln_test_clear_transform(mln_runtime runtime) {
  MLN_TEST_RPC_OK(mln_rpc_set_resource_transform(
    &rpc.client, runtime, false, rpc.mailbox, 1, NULL
  ));
}

mln_status mln_test_answer_transform(
  uint64_t request, mln_msg_transform_answer answer
) {
  mln_rpc_client client = {0};
  const mln_status result =
    mln_rpc_answer_transform(&client, request, answer, NULL);
  mln_rpc_close(&client);
  return result;
}

mln_status mln_test_transform_request_rewrite(
  uint64_t request, const char* url
) {
  mln_msg_transform_answer answer = {.kind = MLN_TRANSFORM_ANSWER_SEND};
  if (url)
    answer.data.send_value.url =
      (mln_msg_option_string){true, mln_buffer_view_from_cstr(url)};
  return mln_test_answer_transform(request, answer);
}

bool mln_test_await_loading_failure(
  mln_runtime runtime, mln_map map, char* out_message, size_t capacity
) {
  mln_view_runtime_event event = {0};
  return mln_test_await_event(
           runtime, MLN_EVENT_KIND_MAP_LOADING_FAILED, map, &event, out_message,
           capacity
         ) &&
         event.message.size < capacity;
}

typedef struct style_outcome {
  mln_map map;
  bool loaded;
  char message[512];
} style_outcome;

static bool style_settled(const mln_view_runtime_event* event, void* context) {
  style_outcome* outcome = context;
  if (event->source != outcome->map) {
    return false;
  }
  if (event->payload.kind == MLN_EVENT_KIND_MAP_STYLE_LOADED) {
    outcome->loaded = true;
    return true;
  }
  if (event->payload.kind == MLN_EVENT_KIND_MAP_LOADING_FAILED) {
    const size_t size = event->message.size < sizeof(outcome->message)
                          ? event->message.size
                          : sizeof(outcome->message) - 1;
    if (size != 0) memcpy(outcome->message, event->message.data, size);
    outcome->message[size] = '\0';
    return true;
  }
  return false;
}

bool mln_test_await_style_loaded(mln_runtime runtime, mln_map map) {
  style_outcome outcome = {.map = map, .message = "the style never settled"};
  const bool settled = mln_test_await_event_matching(
    runtime, style_settled, &outcome, mln_test_deadline_default()
  );
  if (!settled || !outcome.loaded) {
    TEST_MESSAGE(outcome.message);
  }
  return settled && outcome.loaded;
}

mln_test_response mln_test_text_response(const char* text) {
  return (mln_test_response){
    .metadata.outcome.kind = MLN_RESOURCE_OUTCOME_DATA,
    .body.data = (const uint8_t*)text,
    .body.size = text == NULL ? 0 : strlen(text),
  };
}

mln_test_response mln_test_error_response(
  uint32_t reason, const char* message
) {
  return (mln_test_response){
    .metadata.outcome.kind = MLN_RESOURCE_OUTCOME_FAIL,
    .metadata.outcome.data.fail_value.reason = reason,
    .metadata.outcome.data.fail_value.message =
      mln_buffer_view_from_cstr(message),
  };
}

mln_status mln_test_request_answer(
  uint64_t handle, const mln_test_response* response
) {
  mln_rpc_client client = {0};
  const mln_status result = mln_rpc_answer_resource(
    &client, handle, response->metadata, response->body, NULL
  );
  mln_rpc_close(&client);
  return result;
}

mln_status mln_test_request_cancelled(uint64_t handle, bool* cancelled) {
  mln_rpc_client client = {0};
  const mln_status result =
    mln_rpc_resource_cancelled(&client, handle, cancelled, NULL);
  mln_rpc_close(&client);
  return result;
}

mln_status mln_test_request_pass_through(uint64_t handle) {
  const mln_test_response answer = {
    .metadata.outcome.kind = MLN_RESOURCE_OUTCOME_PASS_THROUGH
  };
  return mln_test_request_answer(handle, &answer);
}

static void copy_text(mln_buffer_view text, char* out, size_t capacity) {
  size_t len = text.size < capacity ? text.size : capacity - 1;
  if (len) memcpy(out, text.data, len);
  out[len] = 0;
}

static void scripted_provider(
  void* user_data, const mln_view_notice* notice, mln_buffer_view bulk
) {
  (void)bulk;
  uint64_t handle;
  const mln_msg_resource_request* request = mln_test_resource(notice, &handle);
  if (!request) return;
  mln_test_provider* provider = user_data;
  const mln_test_provided_resource* match = NULL;
  bool repeat = false;
  for (size_t index = 0; index < provider->resource_count; index += 1) {
    const char* url = provider->resources[index].url;
    if (
      strlen(url) == request->url.size &&
      memcmp(url, request->url.data, request->url.size) == 0
    ) {
      match = &provider->resources[index];
      repeat = atomic_fetch_add(&provider->matches[index], 1) > 0;
      break;
    }
  }
  const bool held = match != NULL && (repeat ? match->later_held : match->held);

  const int slot = atomic_fetch_add(&provider->request_count, 1);
  if (slot < MLN_TEST_PROVIDER_REQUEST_CAPACITY) {
    mln_test_provider_request* record = &provider->requests[slot];
    copy_text(
      request->url, record->requested_url, sizeof(record->requested_url)
    );
    record->kind = request->resource_type;
    record->usage = request->usage;
    record->range = request->range;
    record->prior_modified_unix_ms = request->prior_modified_unix_ms;
    record->prior_expires_unix_ms = request->prior_expires_unix_ms;
    record->has_prior_etag = request->prior_etag.size != 0;
    copy_text(
      request->prior_etag, record->prior_etag, sizeof(record->prior_etag)
    );
    record->prior_data_size = bulk.size;
    record->handle = held ? handle : MLN_HANDLE_NULL;
    atomic_store(&record->recorded, true);
  }
  mln_test_pulse();

  if (held) {
    return;
  }
  mln_test_response response;
  if (match == NULL) {
    response = mln_test_error_response(
      MLN_RESOURCE_FAILURE_NOT_FOUND,
      "the test provider has no route for this URL"
    );
  } else if (repeat && match->has_later_response) {
    response = match->later_response;
  } else {
    response = match->response;
  }
  mln_test_request_answer(handle, &response);
}

mln_test_provider* mln_test_provider_create(
  const mln_test_provided_resource* resources, size_t resource_count
) {
  mln_test_provider* provider = calloc(1, sizeof(*provider));
  TEST_ASSERT_NOT_NULL(provider);
  provider->resources = resources;
  provider->resource_count = resource_count;
  // One spare slot keeps an empty table's allocation non-null.
  provider->matches = calloc(resource_count + 1, sizeof(atomic_int));
  TEST_ASSERT_NOT_NULL(provider->matches);
  for (size_t index = 0; index < resource_count; index += 1) {
    atomic_init(&provider->matches[index], 0);
  }
  atomic_init(&provider->request_count, 0);
  for (size_t index = 0; index < MLN_TEST_PROVIDER_REQUEST_CAPACITY;
       index += 1) {
    atomic_init(&provider->requests[index].recorded, false);
  }
  return provider;
}

void mln_test_provider_destroy(mln_test_provider* provider) {
  if (provider != NULL) {
    if (provider->host.mailbox) mln_test_host_close(&provider->host);
    free(provider->matches);
  }
  free(provider);
}

void mln_test_provider_install(
  mln_runtime runtime, mln_test_provider* provider
) {
  mln_test_serve(runtime, &provider->host, scripted_provider, provider);
}

const mln_test_provider_request* mln_test_provider_request_at(
  mln_test_provider* provider, const char* url, int index
) {
  int count = atomic_load(&provider->request_count);
  if (count > MLN_TEST_PROVIDER_REQUEST_CAPACITY) {
    count = MLN_TEST_PROVIDER_REQUEST_CAPACITY;
  }
  int seen = 0;
  for (int slot = 0; slot < count; slot += 1) {
    const mln_test_provider_request* record = &provider->requests[slot];
    if (!atomic_load(&record->recorded)) {
      continue;
    }
    if (strcmp(record->requested_url, url) == 0) {
      if (seen == index) {
        return record;
      }
      seen += 1;
    }
  }
  return NULL;
}

int mln_test_provider_requests(mln_test_provider* provider, const char* url) {
  int count = 0;
  while (mln_test_provider_request_at(provider, url, count) != NULL) {
    count += 1;
  }
  return count;
}

typedef struct provider_count_target {
  mln_test_provider* provider;
  const char* url;
  int count;
} provider_count_target;

static bool provider_count_reached(void* context) {
  const provider_count_target* target = context;
  return mln_test_provider_requests(target->provider, target->url) >=
         target->count;
}

bool mln_test_provider_wait_for_requests(
  mln_test_provider* provider, const char* url, int count
) {
  provider_count_target target = {
    .provider = provider, .url = url, .count = count
  };
  return mln_test_await(
    provider_count_reached, &target, mln_test_deadline_default(),
    "a request to the scripted provider"
  );
}
