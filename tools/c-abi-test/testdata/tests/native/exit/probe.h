// What the exit programs share: a latch for one completion, and the runtime,
// map, and style that each program leaves live as it exits.
//
// A program sets up native work that keeps native threads busy, then returns
// from main without releasing, clearing, or waiting for anything, so that the
// process exits while the library's threads are still at work. Every callback
// it installs stays installed through the exit.

#ifndef MLN_NATIVE_EXIT_PROBE_H
#define MLN_NATIVE_EXIT_PROBE_H

#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "maplibre_native_c.h"
#include "maplibre_rpc.h"

#ifdef _WIN32
#include <windows.h>
#else
#include <pthread.h>
#endif

// Waits for one completion, which a native thread delivers. The deliverer
// writes the result before it signals, and the waiter reads it after.
typedef struct probe_latch {
#ifdef _WIN32
  HANDLE delivered;
#else
  pthread_mutex_t lock;
  pthread_cond_t changed;
  bool done;
#endif
  mln_status status;
  char diagnostic[MLN_DIAGNOSTIC_MESSAGE_CAPACITY];
} probe_latch;

static inline void probe_latch_init(probe_latch* latch) {
  memset(latch, 0, sizeof(*latch));
#ifdef _WIN32
  latch->delivered = CreateEventW(NULL, TRUE, FALSE, NULL);
#else
  pthread_mutex_init(&latch->lock, NULL);
  pthread_cond_init(&latch->changed, NULL);
#endif
}

static inline void probe_latch_signal(probe_latch* latch, mln_status status) {
#ifdef _WIN32
  latch->status = status;
  SetEvent(latch->delivered);
#else
  pthread_mutex_lock(&latch->lock);
  latch->status = status;
  latch->done = true;
  pthread_cond_broadcast(&latch->changed);
  pthread_mutex_unlock(&latch->lock);
#endif
}

// The program's CTest entry bounds the wait.
static inline mln_status probe_latch_wait(probe_latch* latch) {
#ifdef _WIN32
  WaitForSingleObject(latch->delivered, INFINITE);
  CloseHandle(latch->delivered);
#else
  pthread_mutex_lock(&latch->lock);
  while (!latch->done) {
    pthread_cond_wait(&latch->changed, &latch->lock);
  }
  pthread_mutex_unlock(&latch->lock);
#endif
  if (latch->status != MLN_STATUS_OK && latch->diagnostic[0] != '\0') {
    (void)fprintf(stderr, "%s\n", latch->diagnostic);
  }
  return latch->status;
}

static inline void probe_require(mln_status status, const char* what) {
  if (status != MLN_STATUS_OK) {
    (void)fprintf(stderr, "%s failed with status %d\n", what, (int)status);
    exit(1);
  }
}

// A style whose GeoJSON source keeps the tile workers busy. Its glyph and
// sprite requests reach the resource provider, which fails them, and the
// failures reach the log mailbox.
static const char probe_style_json[] =
  "{\"version\":8,"
  "\"glyphs\":\"custom://glyphs/{fontstack}/{range}.pbf\","
  "\"sprite\":\"custom://sprite\","
  "\"sources\":{\"points\":{\"type\":\"geojson\",\"data\":"
  "\"custom://points.geojson\"}},"
  "\"layers\":["
  "{\"id\":\"background\",\"type\":\"background\","
  "\"paint\":{\"background-color\":\"#204060\"}},"
  "{\"id\":\"circles\",\"type\":\"circle\",\"source\":\"points\","
  "\"paint\":{\"circle-radius\":[\"+\",2,[\"%\",[\"get\",\"n\"],5]]}},"
  "{\"id\":\"labels\",\"type\":\"symbol\",\"source\":\"points\","
  "\"layout\":{\"text-field\":[\"to-string\",[\"get\",\"n\"]],"
  "\"icon-image\":\"marker\"}}]}";

// The GeoJSON data that the style's source loads, which main writes before it
// creates a runtime: 500 points spread over the world.
static char probe_points_json[64 * 1024];

static inline void probe_write_points(void) {
  size_t length = (size_t)snprintf(
    probe_points_json, sizeof(probe_points_json),
    "{\"type\":\"FeatureCollection\",\"features\":["
  );
  for (int index = 0; index < 500; index += 1) {
    length += (size_t)snprintf(
      probe_points_json + length, sizeof(probe_points_json) - length,
      "%s{\"type\":\"Feature\",\"properties\":{\"n\":%d},"
      "\"geometry\":{\"type\":\"Point\",\"coordinates\":[%d,%d]}}",
      index == 0 ? "" : ",", index, (index * 37) % 340 - 170,
      (index * 53) % 160 - 80
    );
  }
  (void)snprintf(
    probe_points_json + length, sizeof(probe_points_json) - length, "]}"
  );
}

static inline bool probe_url(mln_buffer_view url, const char* value) {
  return url.size == strlen(value) && memcmp(url.data, value, url.size) == 0;
}

static inline void probe_provide(uint64_t handle, mln_buffer_view url) {
  const char* body = NULL;
  if (probe_url(url, "custom://style.json")) {
    body = probe_style_json;
  } else if (probe_url(url, "custom://points.geojson")) {
    body = probe_points_json;
  }
  mln_msg_resource_answer answer = {0};
  if (!body) {
    answer.outcome.kind = MLN_RESOURCE_OUTCOME_FAIL;
    answer.outcome.data.fail_value.reason = MLN_RESOURCE_FAILURE_NOT_FOUND;
  }
  mln_rpc_client client = {0};
  (void)mln_rpc_answer_resource(
    &client, handle, answer, mln_buffer_view_from_cstr(body), NULL
  );
  mln_rpc_close(&client);
}

typedef struct probe_provider {
  uint64_t mailbox;
  probe_latch ready;
} probe_provider;

static inline void probe_serve(void* data) {
  probe_provider* host = data;
  mln_reply batch = {0};
  probe_require(
    mln_mailbox_drain(host->mailbox, &batch, NULL), "reading requests"
  );
  mln_wire_reader reader = {batch.message.data, batch.message.length};
  uint64_t count;
  if (!mln_wire_read_u64(&reader, &count)) abort();
  for (uint64_t i = 0; i < count; ++i) {
    mln_msg_envelope envelope;
    if (!mln_wire_read_envelope(&reader, &envelope)) abort();
    if (envelope.correlation) {
      probe_latch_signal(&host->ready, envelope.status);
      continue;
    }
    mln_wire_reader body = {envelope.message.data, envelope.message.size};
    mln_view_notice notice;
    if (!mln_wire_read_notice(&body, &notice)) abort();
    if (notice.kind == MLN_NOTICE_RESOURCE_REQUEST) {
      const mln_msg_resource_task task = notice.data.resource_request_value;
      probe_provide(task.request, task.input.url);
    }
  }
  mln_reply_free(&batch);
}

// Keep a log mailbox alive during process exit, including the log thread.
static inline void probe_start(void) {
  probe_write_points();
  uint64_t mailbox = 0;
  probe_require(
    mln_mailbox_create(NULL, &mailbox, NULL), "creating the log mailbox"
  );
  const mln_msg_log_options options = {
    .subscription = 1, .asynchronous = {true, {true, true, true}}
  };
  mln_rpc_client rpc = {0};
  probe_require(
    mln_rpc_set_logging(
      &rpc, (mln_msg_option_log_options){true, options}, mailbox, 1, NULL
    ),
    "subscribing to logs"
  );
  mln_rpc_close(&rpc);
}

static inline mln_runtime probe_create_runtime(void) {
  mln_rpc_client rpc = {0};
  mln_runtime runtime = MLN_HANDLE_NULL;
  probe_require(
    mln_rpc_create_runtime(&rpc, (mln_msg_create_runtime){0}, &runtime, NULL),
    "creating a runtime"
  );
  // The probe deliberately leaves the runtime live through process exit.
  probe_provider* provider = calloc(1, sizeof(*provider));
  if (!provider) abort();
  probe_latch_init(&provider->ready);
  const mln_wake wake = {
    .callback = probe_serve, .user_data = provider, .release_user_data = free
  };
  probe_require(
    mln_mailbox_create(&wake, &provider->mailbox, NULL),
    "creating a provider mailbox"
  );
  const mln_msg_option_resource_provider input = {.present = true};
  probe_require(
    mln_rpc_set_resource_provider(
      &rpc, runtime, input, provider->mailbox, 1, NULL
    ),
    "installing the resource provider"
  );
  probe_require(probe_latch_wait(&provider->ready), "waiting for the provider");
  mln_rpc_close(&rpc);
  return runtime;
}

static inline void probe_rpc_ready(void* latch) {
  probe_latch_signal(latch, MLN_STATUS_OK);
}

static inline uint64_t probe_mailbox(probe_latch* latch) {
  probe_latch_init(latch);
  const mln_wake wake = {.callback = probe_rpc_ready, .user_data = latch};
  uint64_t mailbox = 0;
  probe_require(mln_mailbox_create(&wake, &mailbox, NULL), "creating mailbox");
  return mailbox;
}

static inline void probe_wait_reply(
  mln_rpc_client* client, uint64_t mailbox, probe_latch* latch
) {
  probe_require(probe_latch_wait(latch), "waiting for a reply");
  probe_require(
    mln_mailbox_drain(mailbox, &client->reply, NULL), "reading the reply"
  );
  mln_wire_reader reader = {
    client->reply.message.data, client->reply.message.length
  };
  uint64_t count;
  mln_msg_envelope envelope;
  if (
    !mln_wire_read_u64(&reader, &count) || count != 1 ||
    !mln_wire_read_envelope(&reader, &envelope)
  )
    exit(1);
  probe_require(envelope.status, "completing a call");
  mln_handle_dispose(mailbox, NULL);
}

static inline mln_map probe_empty_map(mln_runtime runtime) {
  probe_latch latch;
  const uint64_t mailbox = probe_mailbox(&latch);
  mln_rpc_client client = {0};
  const mln_msg_create_map options = {
    .initial_extent = {.width = 256, .height = 256, .scale_factor = 1.0}
  };
  mln_map map = MLN_HANDLE_NULL;
  probe_require(
    mln_rpc_create_map(&client, runtime, options, mailbox, 1, &map, NULL),
    "creating a map"
  );
  probe_wait_reply(&client, mailbox, &latch);
  mln_rpc_close(&client);
  return map;
}

// Starts loading the probe's style without waiting for the load.
static inline mln_map probe_create_map(mln_runtime runtime) {
  const mln_map map = probe_empty_map(runtime);
  mln_rpc_client client = {0};
  probe_require(
    mln_rpc_set_style_url(
      &client, map, mln_buffer_view_from_cstr("custom://style.json"), 0, 0, NULL
    ),
    "setting the style"
  );
  mln_rpc_close(&client);
  return map;
}

#endif
