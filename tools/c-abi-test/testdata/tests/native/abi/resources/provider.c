// The resource provider.

#include "support/map.h"
#include "support/resources.h"
#include "support/test_support.h"
#if MLN_TEST_PLATFORM_HTTP
#include "support/http_server.h"
#endif

static const char unsupported_scheme_style_url[] =
  "jar:file:/packaged/style.json";
static const char credentialed_unsupported_scheme_style_url[] =
  "jar://user:password@archive/packaged/style.json?access_token=secret#token";
static const char inline_style_json[] =
  "{\"version\":8,\"sources\":{},\"layers\":[]}";

static void pass_through_provider(
  void* user_data, const mln_resource_request_info* info,
  mln_resource_request handle
) {
  (void)user_data;
  (void)info;
  mln_test_request_pass_through(handle);
}

static void count_runtime_callback_release(void* user_data) {
  atomic_fetch_add((atomic_int*)user_data, 1);
  mln_test_pulse();
}

static mln_status submit_provider(
  void* context, const void* descriptor, mln_diagnostic* diagnostic
) {
  mln_test_completion completion = mln_test_completion_default(0);
  const mln_status status = mln_runtime_set_resource_provider(
    *(const mln_runtime*)context, descriptor, &completion.descriptor, diagnostic
  );
  if (status == MLN_STATUS_OK) {
    (void)mln_test_completion_finish(&completion);
  } else {
    mln_test_completion_reject(&completion);
  }
  mln_test_completion_destroy(&completion);
  return status;
}

static void provider_with_zero_size(void* descriptor) {
  ((mln_resource_provider*)descriptor)->size = 0;
}

static void provider_without_callback(void* descriptor) {
  ((mln_resource_provider*)descriptor)->callback = NULL;
}

static const mln_test_validation_case provider_cases[] = {
  {"a well-formed provider", NULL, MLN_STATUS_OK, NULL},
  {"a zero size", provider_with_zero_size, MLN_STATUS_INVALID_ARGUMENT, "size"},
  {"a null callback", provider_without_callback, MLN_STATUS_INVALID_ARGUMENT,
   "callback"},
};

static void resource_provider_registration_validates_its_descriptor(void) {
  mln_runtime runtime = mln_test_create_runtime();
  const mln_resource_provider provider = {
    .size = sizeof(mln_resource_provider),
    .callback = pass_through_provider,
  };
  mln_test_run_validation_table(
    provider_cases, sizeof(provider_cases) / sizeof(provider_cases[0]),
    &provider, sizeof(provider), submit_provider, &runtime
  );
  MLN_TEST_INVALID(mln_test_set_resource_provider(runtime, NULL));
  MLN_TEST_INVALID(mln_test_clear_resource_provider(MLN_HANDLE_NULL));
  mln_test_destroy_runtime(runtime);
}

static void resource_provider_registration_releases_owned_state(void) {
  atomic_int release_count;
  atomic_init(&release_count, 0);
  const mln_resource_provider provider = {
    .size = sizeof(mln_resource_provider),
    .callback = pass_through_provider,
    .user_data = &release_count,
    .release_user_data = count_runtime_callback_release,
  };

  mln_completion rejected = mln_test_discard_completion();
  MLN_TEST_INVALID(mln_runtime_set_resource_provider(
    MLN_HANDLE_NULL, &provider, &rejected, NULL
  ));
  TEST_ASSERT_EQUAL_INT(0, atomic_load(&release_count));

  mln_runtime runtime = mln_test_create_runtime();
  MLN_TEST_OK(mln_test_set_resource_provider(runtime, &provider));
  TEST_ASSERT_EQUAL_INT(0, atomic_load(&release_count));
  MLN_TEST_OK(mln_test_set_resource_provider(runtime, &provider));
  TEST_ASSERT_EQUAL_INT(1, atomic_load(&release_count));
  MLN_TEST_OK(mln_test_clear_resource_provider(runtime));
  TEST_ASSERT_EQUAL_INT(2, atomic_load(&release_count));
  MLN_TEST_OK(mln_test_set_resource_provider(runtime, &provider));
  mln_test_destroy_runtime(runtime);
  TEST_ASSERT_EQUAL_INT(3, atomic_load(&release_count));
}

static void custom_provider_request_handles_reject_raw_null_handles(void) {
  mln_resource_request_release(MLN_HANDLE_NULL);
  MLN_TEST_INVALID(mln_resource_request_pass_through(MLN_HANDLE_NULL, NULL));
  const mln_resource_response response =
    mln_test_text_response(inline_style_json);
  bool cancelled = false;
  MLN_TEST_INVALID(
    mln_resource_request_is_cancelled(MLN_HANDLE_NULL, &cancelled, NULL)
  );
  MLN_TEST_INVALID(
    mln_resource_request_complete(MLN_HANDLE_NULL, &response, NULL)
  );
  const mln_completion completion = mln_test_discard_completion();
  MLN_TEST_INVALID(
    mln_resource_request_wait_for_cancellation(MLN_HANDLE_NULL, &completion, NULL)
  );
}

typedef struct provider_request_probe {
  atomic_bool entered;
} provider_request_probe;

typedef struct cross_thread_provider_submission {
  mln_runtime runtime;
  mln_resource_provider provider;
  mln_status status;
  mln_test_completion completion;
} cross_thread_provider_submission;

static void submit_provider_from_thread(void* user_data) {
  cross_thread_provider_submission* submission = user_data;
  submission->status = mln_runtime_set_resource_provider(
    submission->runtime, &submission->provider,
    &submission->completion.descriptor, NULL
  );
}

static void recording_resource_provider(
  void* user_data, const mln_resource_request_info* info,
  mln_resource_request handle
) {
  (void)info;
  provider_request_probe* probe = user_data;
  mln_test_flag_set(&probe->entered);
  // Releasing the request unanswered fails it, which keeps it off the network.
  mln_resource_request_release(handle);
}

static void resource_provider_command_copies_cross_thread_descriptor(void) {
  provider_request_probe probe = {0};
  mln_runtime runtime = mln_test_create_runtime();
  cross_thread_provider_submission submission = {
    .runtime = runtime,
    .provider =
      {
        .size = sizeof(mln_resource_provider),
        .callback = recording_resource_provider,
        .user_data = &probe,
      },
    .status = MLN_STATUS_NATIVE_ERROR,
    .completion = mln_test_completion_default(0),
  };
  mln_test_thread* thread =
    mln_test_thread_start(submit_provider_from_thread, &submission);
  TEST_ASSERT_NOT_NULL(thread);
  mln_test_thread_join(thread);
  MLN_TEST_OK(submission.status);

  // The accepted command owns the descriptor shape, not this binding storage.
  submission.provider.callback = NULL;
  submission.provider.user_data = NULL;
  MLN_TEST_OK(mln_test_completion_finish(&submission.completion));
  mln_test_completion_destroy(&submission.completion);

  mln_map map = mln_test_create_map(runtime);
  MLN_TEST_OK(mln_test_map_set_style_url(map, "custom://copied.json"));
  char message[512];
  TEST_ASSERT_TRUE(
    mln_test_await_loading_failure(runtime, map, message, sizeof(message))
  );
  TEST_ASSERT_TRUE(atomic_load(&probe.entered));
  TEST_ASSERT_NOT_NULL(strstr(message, "released without a response"));
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

typedef struct dropped_request_probe {
  _Atomic mln_resource_request handle;
} dropped_request_probe;

static void claim_resource_request(
  void* user_data, const mln_resource_request_info* info,
  mln_resource_request handle
) {
  (void)info;
  dropped_request_probe* probe = user_data;
  atomic_store(&probe->handle, handle);
  mln_test_pulse();
}

static bool dropped_request_claimed(void* context) {
  dropped_request_probe* probe = context;
  return atomic_load(&probe->handle) != MLN_HANDLE_NULL;
}

static mln_map start_claimed_request(
  mln_runtime runtime, dropped_request_probe* probe
) {
  const mln_resource_provider provider = {
    .size = sizeof(mln_resource_provider),
    .callback = claim_resource_request,
    .user_data = probe,
  };
  MLN_TEST_OK(mln_test_set_resource_provider(runtime, &provider));
  mln_map map = mln_test_create_map(runtime);
  MLN_TEST_OK(
    mln_test_map_set_style_url(map, "custom://dropped-request-style.json")
  );
  TEST_ASSERT_TRUE(mln_test_await(
    dropped_request_claimed, probe, mln_test_deadline_default(),
    "the provider to claim the request"
  ));
  return map;
}

static void releasing_a_claimed_request_without_a_response_fails_it(void) {
  dropped_request_probe probe = {0};
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = start_claimed_request(runtime, &probe);
  mln_resource_request_release(atomic_load(&probe.handle));
  char message[512];
  TEST_ASSERT_TRUE(
    mln_test_await_loading_failure(runtime, map, message, sizeof(message))
  );
  TEST_ASSERT_NOT_NULL(strstr(message, "released without a response"));
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

static const mln_resource_response invalid_etag_response = {
  .size = sizeof(mln_resource_response),
  .status = MLN_RESOURCE_RESPONSE_STATUS_OK,
  .etag = MLN_BUFFER_LITERAL("before\0after"),
};

// Answers its request inline with a response that native refuses.
static void refuse_inline(
  void* user_data, const mln_resource_request_info* info,
  mln_resource_request handle
) {
  (void)info;
  atomic_int* status = user_data;
  atomic_store(
    status, mln_resource_request_complete(handle, &invalid_etag_response, NULL)
  );
}

// An answer that native refuses ends the request as a release does, inside
// the provider callback or after it returns.
static void a_refused_answer_fails_its_request(void) {
  static atomic_int inline_status;
  for (int inline_answer = 0; inline_answer < 2; ++inline_answer) {
    mln_runtime runtime = mln_test_create_runtime();
    mln_map map = MLN_HANDLE_NULL;
    if (inline_answer) {
      atomic_store(&inline_status, MLN_STATUS_OK);
      const mln_resource_provider provider = {
        .size = sizeof(mln_resource_provider),
        .callback = refuse_inline,
        .user_data = &inline_status,
      };
      MLN_TEST_OK(mln_test_set_resource_provider(runtime, &provider));
      map = mln_test_create_map(runtime);
      MLN_TEST_OK(mln_test_map_set_style_url(map, "custom://refused.json"));
    } else {
      dropped_request_probe probe = {0};
      map = start_claimed_request(runtime, &probe);
      const mln_resource_request handle = atomic_load(&probe.handle);
      MLN_TEST_INVALID(
        mln_resource_request_complete(handle, &invalid_etag_response, NULL)
      );
      bool cancelled = false;
      MLN_TEST_INVALID_STATE(
        mln_resource_request_is_cancelled(handle, &cancelled, NULL)
      );
    }
    char message[512];
    TEST_ASSERT_TRUE(
      mln_test_await_loading_failure(runtime, map, message, sizeof(message))
    );
    TEST_ASSERT_NOT_NULL(strstr(message, "released without a response"));
    if (inline_answer) MLN_TEST_INVALID(atomic_load(&inline_status));
    mln_test_destroy_map(map);
    mln_test_destroy_runtime(runtime);
  }
}

static atomic_int completed_handle_reuse = MLN_STATUS_OK;

// Completes its request inline, then tries to answer it again through the
// consumed handle.
static void complete_inline(
  void* user_data, const mln_resource_request_info* info,
  mln_resource_request handle
) {
  (void)user_data;
  (void)info;
  const mln_resource_response response =
    mln_test_text_response(inline_style_json);
  if (mln_resource_request_complete(handle, &response, NULL) != MLN_STATUS_OK) {
    return;
  }
  atomic_store(
    &completed_handle_reuse, mln_resource_request_pass_through(handle, NULL)
  );
}

static void a_request_completed_inside_its_callback_consumes_its_handle(void) {
  atomic_store(&completed_handle_reuse, MLN_STATUS_OK);
  mln_runtime runtime = mln_test_create_runtime();
  const mln_resource_provider provider = {
    .size = sizeof(mln_resource_provider),
    .callback = complete_inline,
  };
  MLN_TEST_OK(mln_test_set_resource_provider(runtime, &provider));
  mln_map map = mln_test_create_map(runtime);
  MLN_TEST_OK(mln_test_map_set_style_url(map, "custom://completed.json"));
  TEST_ASSERT_TRUE(mln_test_await_style_loaded(runtime, map));
  MLN_TEST_INVALID_STATE(atomic_load(&completed_handle_reuse));
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

// A resource request is not a child of its runtime.
static void a_released_request_does_not_hold_its_runtime_open(void) {
  dropped_request_probe probe = {0};
  // The case releases both handles itself, so it creates them untracked.
  mln_runtime runtime = MLN_HANDLE_NULL;
  mln_runtime_options options = {.size = sizeof(mln_runtime_options)};
  MLN_TEST_OK(mln_runtime_create(&options, &runtime, MLN_TEST_DIAGNOSTIC));
  const mln_resource_provider provider = {
    .size = sizeof(mln_resource_provider),
    .callback = claim_resource_request,
    .user_data = &probe,
  };
  MLN_TEST_OK(mln_test_set_resource_provider(runtime, &provider));
  mln_map map = MLN_HANDLE_NULL;
  const mln_map_options map_options = mln_test_map_options();
  MLN_TEST_OK(mln_test_map_create_status(runtime, &map_options, &map));
  MLN_TEST_OK(
    mln_test_map_set_style_url(map, "custom://dropped-request-style.json")
  );
  TEST_ASSERT_TRUE(mln_test_await(
    dropped_request_claimed, &probe, mln_test_deadline_default(),
    "the provider to claim the request"
  ));

  mln_test_gate gate;
  mln_test_gate_init(&gate);
  TEST_ASSERT_TRUE_MESSAGE(
    mln_test_park_map_worker(map, &gate), "the runtime worker never parked"
  );

  // The failure goes to the parked worker's queue.
  mln_resource_request_release(atomic_load(&probe.handle));
  mln_test_completion map_release = mln_test_completion_default(0);
  const mln_status map_status =
    mln_map_release(map, &map_release.descriptor, MLN_TEST_DIAGNOSTIC);
  mln_test_completion runtime_release = mln_test_completion_default(0);
  const mln_status runtime_status = mln_runtime_release(
    runtime, &runtime_release.descriptor, MLN_TEST_DIAGNOSTIC
  );
  mln_test_gate_release(&gate);

  MLN_TEST_OK_MESSAGE(map_status, mln_test_last_error());
  MLN_TEST_OK_MESSAGE(runtime_status, mln_test_last_error());
  MLN_TEST_OK(mln_test_completion_finish(&map_release));
  MLN_TEST_OK(mln_test_completion_finish(&runtime_release));
  mln_test_completion_destroy(&map_release);
  mln_test_completion_destroy(&runtime_release);
}

static void a_held_request_does_not_hold_its_runtime_open(void) {
  dropped_request_probe probe = {0};
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = start_claimed_request(runtime, &probe);
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);

  const mln_resource_request handle = atomic_load(&probe.handle);
  mln_resource_request_release(handle);
}

static void unsupported_style_url_scheme_names_scheme_and_url(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  MLN_TEST_OK(mln_test_map_set_style_url(map, unsupported_scheme_style_url));
  char message[512];
  TEST_ASSERT_TRUE(
    mln_test_await_loading_failure(runtime, map, message, sizeof(message))
  );
  TEST_ASSERT_NOT_NULL(strstr(message, unsupported_scheme_style_url));
  TEST_ASSERT_NOT_NULL(strstr(message, "\"jar\""));
  TEST_ASSERT_NOT_NULL(strstr(message, "mln_runtime_set_resource_provider"));
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

static void unsupported_style_url_diagnostic_redacts_credentials(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  MLN_TEST_OK(
    mln_test_map_set_style_url(map, credentialed_unsupported_scheme_style_url)
  );
  char message[512];
  TEST_ASSERT_TRUE(
    mln_test_await_loading_failure(runtime, map, message, sizeof(message))
  );
  TEST_ASSERT_NOT_NULL(strstr(message, "jar://archive/packaged/style.json"));
  TEST_ASSERT_NULL(strstr(message, "user"));
  TEST_ASSERT_NULL(strstr(message, "password"));
  TEST_ASSERT_NULL(strstr(message, "access_token"));
  TEST_ASSERT_NULL(strstr(message, "secret"));
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

static void unsupported_style_url_names_declining_provider(void) {
  mln_runtime runtime = mln_test_create_runtime();
  const mln_resource_provider provider = {
    .size = sizeof(mln_resource_provider),
    .callback = pass_through_provider,
  };
  MLN_TEST_OK(mln_test_set_resource_provider(runtime, &provider));
  mln_map map = mln_test_create_map(runtime);
  MLN_TEST_OK(mln_test_map_set_style_url(map, unsupported_scheme_style_url));
  char message[512];
  TEST_ASSERT_TRUE(
    mln_test_await_loading_failure(runtime, map, message, sizeof(message))
  );
  TEST_ASSERT_NOT_NULL(strstr(message, "registered resource provider"));
  TEST_ASSERT_NOT_NULL(strstr(message, "declined"));
  TEST_ASSERT_NULL(strstr(message, "register a resource provider"));
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

typedef struct cancel_probe {
  atomic_bool provider_entered;
  // Whether the provider asks for the request's cancellation, and answers
  // the request after it does.
  bool skip_cancellation;
  bool answer;
  atomic_bool rejected_invalid_completions;
  atomic_int cancellation_status;
  atomic_int second_cancellation_status;
  mln_test_completion cancellation;
  _Atomic mln_resource_request handle;
} cancel_probe;

static bool rejects_invalid_completions(mln_resource_request handle) {
  mln_completion undersized = mln_test_discard_completion();
  undersized.size -= 1;
  return mln_resource_request_wait_for_cancellation(handle, NULL, NULL) ==
           MLN_STATUS_INVALID_ARGUMENT &&
         mln_resource_request_wait_for_cancellation(handle, &undersized, NULL) ==
           MLN_STATUS_INVALID_ARGUMENT;
}

static void cancel_probe_resource_provider(
  void* user_data, const mln_resource_request_info* info,
  mln_resource_request handle
) {
  (void)info;
  cancel_probe* probe = user_data;
  atomic_store(&probe->handle, handle);
  if (!probe->skip_cancellation) {
    atomic_store(
      &probe->rejected_invalid_completions,
      rejects_invalid_completions(handle)
    );
    atomic_store(
      &probe->cancellation_status,
      mln_resource_request_wait_for_cancellation(
        handle, &probe->cancellation.descriptor, NULL
      )
    );
    // A request takes one pending cancellation.
    const mln_completion again = mln_test_discard_completion();
    atomic_store(
      &probe->second_cancellation_status,
      mln_resource_request_wait_for_cancellation(handle, &again, NULL)
    );
  }
  if (probe->answer) {
    mln_test_request_pass_through(handle);
  }
  mln_test_flag_set(&probe->provider_entered);
}

static mln_map start_cancel_probe_request(
  mln_runtime runtime, cancel_probe* probe
) {
  probe->cancellation = mln_test_completion_default(sizeof(bool));
  const mln_resource_provider provider = {
    .size = sizeof(mln_resource_provider),
    .callback = cancel_probe_resource_provider,
    .user_data = probe,
  };
  MLN_TEST_OK(mln_test_set_resource_provider(runtime, &provider));
  mln_map map = mln_test_create_map(runtime);
  MLN_TEST_OK(mln_test_map_set_style_url(map, "custom://cancel-style.json"));
  TEST_ASSERT_TRUE(mln_test_wait_for_flag(&probe->provider_entered));
  if (!probe->skip_cancellation) {
    TEST_ASSERT_TRUE(atomic_load(&probe->rejected_invalid_completions));
    MLN_TEST_OK(atomic_load(&probe->cancellation_status));
    MLN_TEST_INVALID_STATE(atomic_load(&probe->second_cancellation_status));
  }
  return map;
}

// The cancellation's completion, once it arrives: whether the library
// cancelled the request.
static bool cancellation_result(cancel_probe* probe) {
  bool cancelled = false;
  MLN_TEST_OK(mln_test_completion_finish_value(
    &probe->cancellation, &cancelled, sizeof(cancelled)
  ));
  mln_test_completion_destroy(&probe->cancellation);
  return cancelled;
}

// Destroying the map discards its pending style request, and MapLibre then
// cancels the handled request.
static void a_cancellation_completes_when_the_map_discards_its_request(void) {
  cancel_probe probe = {0};
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = start_cancel_probe_request(runtime, &probe);
  TEST_ASSERT_FALSE(mln_test_completion_poll(&probe.cancellation));

  mln_test_destroy_map(map);
  TEST_ASSERT_TRUE(cancellation_result(&probe));
  const mln_resource_request handle = atomic_load(&probe.handle);
  bool cancelled = false;
  MLN_TEST_OK(mln_resource_request_is_cancelled(handle, &cancelled, NULL));
  TEST_ASSERT_TRUE(cancelled);

  // An answer to a cancelled request fails and still ends the handle.
  const mln_resource_response response =
    mln_test_text_response(inline_style_json);
  MLN_TEST_INVALID_STATE(
    mln_resource_request_complete(handle, &response, NULL)
  );
  MLN_TEST_INVALID_STATE(
    mln_resource_request_is_cancelled(handle, &cancelled, NULL)
  );
  mln_test_destroy_runtime(runtime);
}

// Cancellation lands on a MapLibre thread with nothing waiting for it, so the
// wait re-checks the request's cancelled state.
typedef struct cancelled_poll {
  mln_resource_request handle;
  bool cancelled;
  mln_status status;
} cancelled_poll;

static bool request_reports_cancelled(void* context) {
  cancelled_poll* poll = context;
  poll->status =
    mln_resource_request_is_cancelled(poll->handle, &poll->cancelled, NULL);
  return poll->status != MLN_STATUS_OK || poll->cancelled;
}

static void a_late_cancellation_completes_at_once(void) {
  cancel_probe probe = {.skip_cancellation = true};
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = start_cancel_probe_request(runtime, &probe);
  mln_test_destroy_map(map);
  const mln_resource_request handle = atomic_load(&probe.handle);

  cancelled_poll poll = {.handle = handle, .status = MLN_STATUS_OK};
  TEST_ASSERT_TRUE(mln_test_await(
    request_reports_cancelled, &poll, mln_test_deadline_default(),
    "the request to report cancelled"
  ));
  MLN_TEST_OK(poll.status);
  TEST_ASSERT_TRUE(poll.cancelled);

  MLN_TEST_OK(mln_resource_request_wait_for_cancellation(
    handle, &probe.cancellation.descriptor, NULL
  ));
  TEST_ASSERT_TRUE(cancellation_result(&probe));
  mln_resource_request_release(handle);
  mln_test_destroy_runtime(runtime);
}

static void a_cancellation_completes_with_false_once_the_request_is_answered(
  void
) {
  cancel_probe probe = {.answer = true};
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = start_cancel_probe_request(runtime, &probe);
  TEST_ASSERT_FALSE(cancellation_result(&probe));
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

// The archive is unanswered, so nothing past the header is asked for.
static void a_pmtiles_request_carries_its_byte_range(void) {
  static const char style_url[] = "custom://pmtiles/style.json";
  static const char archive_url[] = "custom://pmtiles/archive.pmtiles";
  static const char style_json[] =
    "{\"version\":8,\"sources\":{\"archive\":{\"type\":\"vector\","
    "\"url\":\"pmtiles://custom://pmtiles/archive.pmtiles\"}},"
    "\"layers\":[]}";
  static const mln_test_provided_resource resources[] = {
    {.url = style_url,
     .response = {
       .status = MLN_RESOURCE_RESPONSE_STATUS_OK,
       .bytes = (const uint8_t*)style_json,
       .byte_count = sizeof(style_json) - 1,
     }},
  };
  mln_test_provider* provider = mln_test_provider_create(resources, 1);
  mln_runtime runtime = mln_test_create_runtime();
  mln_test_provider_install(runtime, provider);
  mln_map map = mln_test_create_map(runtime);
  MLN_TEST_OK(mln_test_map_set_style_url(map, style_url));
  TEST_ASSERT_TRUE(
    mln_test_provider_wait_for_requests(provider, archive_url, 1)
  );

  const mln_test_provider_request* style =
    mln_test_provider_request_at(provider, style_url, 0);
  TEST_ASSERT_NOT_NULL(style);
  TEST_ASSERT_EQUAL_UINT32(MLN_RESOURCE_KIND_STYLE, style->kind);
  TEST_ASSERT_BITS_LOW(MLN_RESOURCE_REQUEST_INFO_RANGE, style->fields);

  const mln_test_provider_request* archive =
    mln_test_provider_request_at(provider, archive_url, 0);
  TEST_ASSERT_NOT_NULL(archive);
  TEST_ASSERT_EQUAL_UINT32(MLN_RESOURCE_KIND_SOURCE, archive->kind);
  TEST_ASSERT_BITS_HIGH(MLN_RESOURCE_REQUEST_INFO_RANGE, archive->fields);
  TEST_ASSERT_EQUAL_UINT64(0, archive->range.start);
  TEST_ASSERT_GREATER_THAN_UINT64(archive->range.start, archive->range.end);
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
  mln_test_provider_destroy(provider);
}

// One vector source with one tile at zoom 0, which a 64 by 64 static map
// requests once.
static const char tiled_style_json[] =
  "{\"version\":8,\"sources\":{\"tiles\":{\"type\":\"vector\",\"tiles\":"
  "[\"custom://tiles/{z}/{x}/{y}.pbf\"],\"minzoom\":0,\"maxzoom\":0}},"
  "\"layers\":[{\"id\":\"fill\",\"type\":\"fill\",\"source\":\"tiles\","
  "\"source-layer\":\"any\"}]}";
static const char tile_url[] = "custom://tiles/0/0/0.pbf";

typedef struct tile_answer_case {
  const char* label;
  mln_resource_response response;
  // Whether the still image completes. A tile error fails it; a tile that
  // does not exist, or has no content, renders as an empty tile.
  bool renders;
} tile_answer_case;

static const tile_answer_case tile_answer_cases[] = {
  {"an empty tile", {.status = MLN_RESOURCE_RESPONSE_STATUS_OK}, true},
  {"no content", {.status = MLN_RESOURCE_RESPONSE_STATUS_NO_CONTENT}, true},
  {"not found",
   {.status = MLN_RESOURCE_RESPONSE_STATUS_ERROR,
    .error_reason = MLN_RESOURCE_ERROR_REASON_NOT_FOUND,
    .error_message = MLN_BUFFER_LITERAL("tile not found")},
   true},
  {"a server error",
   {.status = MLN_RESOURCE_RESPONSE_STATUS_ERROR,
    .error_reason = MLN_RESOURCE_ERROR_REASON_SERVER,
    .error_message = MLN_BUFFER_LITERAL("tile server error")},
   false},
};

static void a_tile_answer_decides_whether_the_map_renders(void) {
  for (size_t index = 0;
       index < sizeof(tile_answer_cases) / sizeof(tile_answer_cases[0]);
       index += 1) {
    const tile_answer_case* row = &tile_answer_cases[index];
    const mln_test_provided_resource resources[] = {
      {.url = tile_url, .response = row->response},
    };
    mln_test_provider* provider = mln_test_provider_create(resources, 1);
    mln_runtime runtime = mln_test_create_runtime();
    mln_test_provider_install(runtime, provider);
    mln_map_options options = mln_test_map_options();
    options.initial_extent =
      (mln_logical_extent){.width = 64, .height = 64, .scale_factor = 1.0};
    options.map_mode = MLN_MAP_MODE_STATIC;
    mln_map map = mln_test_create_map_with_options(runtime, &options);
    mln_test_load_style_and_wait(map, MLN_BUFFER_LITERAL(tiled_style_json));
    mln_test_render_fixture fixture = {0};
    TEST_ASSERT_TRUE(mln_test_render_fixture_create_offscreen(map, &fixture));

    const mln_status still = mln_test_render_still_image(&fixture, map);
    TEST_ASSERT_TRUE_MESSAGE(
      mln_test_provider_requests(provider, tile_url) >= 1, row->label
    );
    if (row->renders) {
      MLN_TEST_OK_MESSAGE(still, row->label);
    } else {
      TEST_ASSERT_NOT_EQUAL_INT_MESSAGE(MLN_STATUS_OK, still, row->label);
      TEST_ASSERT_NOT_EQUAL_INT_MESSAGE(
        MLN_TEST_RENDER_TIMED_OUT, still, row->label
      );
    }
    mln_test_render_fixture_destroy(&fixture);
    mln_test_destroy_map(map);
    mln_test_destroy_runtime(runtime);
    mln_test_provider_destroy(provider);
  }
}

// An answer that the library refuses, such as one with unknown fields bits,
// fails the request as a release without an answer does.
static void a_style_error_reaches_the_loading_failure(void) {
  static const mln_test_provided_resource resources[] = {
    {.url = "custom://described.json",
     .response =
       {
         .status = MLN_RESOURCE_RESPONSE_STATUS_ERROR,
         .error_reason = MLN_RESOURCE_ERROR_REASON_SERVER,
         .error_message = MLN_BUFFER_LITERAL("the style server is down"),
       }},
    {.url = "custom://undescribed.json",
     .response =
       {
         .status = MLN_RESOURCE_RESPONSE_STATUS_ERROR,
         .error_reason = MLN_RESOURCE_ERROR_REASON_NOT_FOUND,
       }},
    {.url = "custom://unknown-field.json",
     .response = {
       .fields = UINT32_C(1) << 31,
       .status = MLN_RESOURCE_RESPONSE_STATUS_OK,
       .bytes = (const uint8_t*)tiled_style_json,
       .byte_count = sizeof(tiled_style_json) - 1,
     }},
  };
  static const char* const expected[] = {
    "loading style failed: the style server is down",
    "loading style failed: resource provider failed",
    "loading style failed: resource request was released without a response",
  };
  const size_t count = sizeof(resources) / sizeof(resources[0]);
  mln_test_provider* provider = mln_test_provider_create(resources, count);
  mln_runtime runtime = mln_test_create_runtime();
  mln_test_provider_install(runtime, provider);
  for (size_t index = 0; index < count; index += 1) {
    mln_map map = mln_test_create_map(runtime);
    MLN_TEST_OK(mln_test_map_set_style_url(map, resources[index].url));
    char message[512];
    TEST_ASSERT_TRUE(
      mln_test_await_loading_failure(runtime, map, message, sizeof(message))
    );
    TEST_ASSERT_EQUAL_STRING(expected[index], message);
    mln_test_destroy_map(map);
  }
  mln_test_destroy_runtime(runtime);
  mln_test_provider_destroy(provider);
}

// The default cache is in memory and lives only while something holds it, so a
// case keeps this map until its next load has read the cache.
static mln_map load_style(mln_runtime runtime, const char* url) {
  mln_map map = mln_test_create_map(runtime);
  MLN_TEST_OK(mln_test_map_set_style_url(map, url));
  TEST_ASSERT_TRUE(mln_test_await_style_loaded(runtime, map));
  return map;
}

static const char cached_style_url[] = "custom://cached-style.json";
// Whole seconds, since the cache stores timestamps at that precision.
static const int64_t style_modified_unix_ms = 1700000000000;
static const int64_t style_expired_unix_ms = 1700000060000;

static mln_resource_response cacheable_style(bool must_revalidate) {
  return (mln_resource_response){
    .size = sizeof(mln_resource_response),
    .fields = MLN_RESOURCE_RESPONSE_MODIFIED_UNIX_MS | MLN_RESOURCE_RESPONSE_EXPIRES_UNIX_MS,
    .status = MLN_RESOURCE_RESPONSE_STATUS_OK,
    .bytes = (const uint8_t*)inline_style_json,
    .byte_count = sizeof(inline_style_json) - 1,
    .must_revalidate = must_revalidate,
    .modified_unix_ms = style_modified_unix_ms,
    .expires_unix_ms = style_expired_unix_ms,
    .etag = MLN_BUFFER_LITERAL("\"v1\""),
  };
}

static void expect_revalidation_of_cached_style(
  const mln_test_provider_request* request, bool carries_prior_data
) {
  TEST_ASSERT_NOT_NULL(request);
  TEST_ASSERT_TRUE(request->has_prior_etag);
  TEST_ASSERT_EQUAL_STRING("\"v1\"", request->prior_etag);
  TEST_ASSERT_TRUE(request->text_terminated);
  TEST_ASSERT_BITS_HIGH(
    MLN_RESOURCE_REQUEST_INFO_PRIOR_MODIFIED_UNIX_MS | MLN_RESOURCE_REQUEST_INFO_PRIOR_EXPIRES_UNIX_MS,
    request->fields
  );
  TEST_ASSERT_EQUAL_INT64(
    style_modified_unix_ms, request->prior_modified_unix_ms
  );
  TEST_ASSERT_EQUAL_INT64(
    style_expired_unix_ms, request->prior_expires_unix_ms
  );
  TEST_ASSERT_EQUAL_size_t(
    carries_prior_data ? sizeof(inline_style_json) - 1 : 0,
    request->prior_data_size
  );
}

// An expired entry that must be revalidated is withheld from the map until the
// provider answers, so the request also carries its bytes.
static void a_not_modified_answer_delivers_the_cached_style(void) {
  const mln_test_provided_resource resources[] = {
    {.url = cached_style_url,
     .response = cacheable_style(true),
     .has_later_response = true,
     .later_response = {
       .status = MLN_RESOURCE_RESPONSE_STATUS_NOT_MODIFIED,
     }},
  };
  mln_test_provider* provider = mln_test_provider_create(resources, 1);
  mln_runtime runtime = mln_test_create_caching_runtime();
  mln_test_provider_install(runtime, provider);
  mln_map first = load_style(runtime, cached_style_url);
  const mln_test_provider_request* initial =
    mln_test_provider_request_at(provider, cached_style_url, 0);
  TEST_ASSERT_NOT_NULL(initial);
  // An absent entity tag is empty lent text.
  TEST_ASSERT_FALSE(initial->has_prior_etag);
  TEST_ASSERT_TRUE(initial->text_terminated);
  TEST_ASSERT_BITS_LOW(MLN_RESOURCE_REQUEST_INFO_PRIOR_MODIFIED_UNIX_MS, initial->fields);
  TEST_ASSERT_EQUAL_size_t(0, initial->prior_data_size);

  mln_map second = load_style(runtime, cached_style_url);
  expect_revalidation_of_cached_style(
    mln_test_provider_request_at(provider, cached_style_url, 1), true
  );
  mln_test_destroy_map(second);
  mln_test_destroy_map(first);
  mln_test_destroy_runtime(runtime);
  mln_test_provider_destroy(provider);
}

static void a_usable_cached_style_loads_before_the_provider_answers(void) {
  const mln_test_provided_resource resources[] = {
    {.url = cached_style_url,
     .response = cacheable_style(false),
     .later_held = true},
  };
  mln_test_provider* provider = mln_test_provider_create(resources, 1);
  mln_runtime runtime = mln_test_create_caching_runtime();
  mln_test_provider_install(runtime, provider);
  mln_map first = load_style(runtime, cached_style_url);

  mln_map map = mln_test_create_map(runtime);
  MLN_TEST_OK(mln_test_map_set_style_url(map, cached_style_url));
  TEST_ASSERT_TRUE(mln_test_await_style_loaded(runtime, map));
  TEST_ASSERT_TRUE(
    mln_test_provider_wait_for_requests(provider, cached_style_url, 2)
  );
  const mln_test_provider_request* revalidation =
    mln_test_provider_request_at(provider, cached_style_url, 1);
  expect_revalidation_of_cached_style(revalidation, false);
  const mln_resource_response not_modified = {
    .size = sizeof(mln_resource_response),
    .status = MLN_RESOURCE_RESPONSE_STATUS_NOT_MODIFIED,
  };
  MLN_TEST_OK(
    mln_resource_request_complete(revalidation->handle, &not_modified, NULL)
  );
  mln_test_destroy_map(map);
  mln_test_destroy_map(first);
  mln_test_destroy_runtime(runtime);
  mln_test_provider_destroy(provider);
}

#if MLN_TEST_PLATFORM_HTTP
static void hand_back_inline(
  void* user_data, const mln_resource_request_info* info,
  mln_resource_request handle
) {
  (void)info;
  atomic_int* status = user_data;
  atomic_store(status, mln_resource_request_pass_through(handle, NULL));
}

static void a_callback_request_can_pass_through_inline_or_later(void) {
  const mln_test_http_route routes[] = {
    {
      .path = "/inline.json",
      .body = (const uint8_t*)inline_style_json,
      .body_size = sizeof(inline_style_json) - 1,
    },
    {
      .path = "/deferred.json",
      .body = (const uint8_t*)inline_style_json,
      .body_size = sizeof(inline_style_json) - 1,
    },
  };
  mln_test_http_server* server = mln_test_http_server_start(routes, 2);
  mln_runtime runtime = mln_test_create_runtime();
  for (int mode = 0; mode < 2; ++mode) {
    char url[256];
    mln_test_http_server_url(server, routes[mode].path, url, sizeof(url));
    static dropped_request_probe probe;
    atomic_store(&probe.handle, MLN_HANDLE_NULL);
    static atomic_int status;
    atomic_store(&status, MLN_STATUS_NATIVE_ERROR);
    const mln_resource_provider provider = {
      .size = sizeof(mln_resource_provider),
      .callback = mode == 0 ? hand_back_inline : claim_resource_request,
      .user_data = mode == 0 ? (void*)&status : (void*)&probe,
    };
    MLN_TEST_OK(mln_test_set_resource_provider(runtime, &provider));
    mln_map map = mln_test_create_map(runtime);
    MLN_TEST_OK(mln_test_map_set_style_url(map, url));
    if (mode == 1) {
      TEST_ASSERT_TRUE(mln_test_await(
        dropped_request_claimed, &probe, mln_test_deadline_default(),
        "the provider to claim the request"
      ));
      const mln_resource_request handle = atomic_load(&probe.handle);
      MLN_TEST_OK(mln_resource_request_pass_through(handle, NULL));
    }
    TEST_ASSERT_TRUE(mln_test_await_style_loaded(runtime, map));
    if (mode == 0) MLN_TEST_STATUS(MLN_STATUS_OK, atomic_load(&status));
    mln_test_destroy_map(map);
  }
  mln_test_destroy_runtime(runtime);
  TEST_ASSERT_EQUAL_INT(
    1, mln_test_http_server_requests(server, "/inline.json")
  );
  TEST_ASSERT_EQUAL_INT(
    1, mln_test_http_server_requests(server, "/deferred.json")
  );
  mln_test_http_server_stop(server);
}
#endif

MLN_TEST_GROUP {
#if MLN_TEST_PLATFORM_HTTP
  RUN_TEST(a_callback_request_can_pass_through_inline_or_later);
#endif
  RUN_TEST(resource_provider_registration_validates_its_descriptor);
  RUN_TEST(resource_provider_registration_releases_owned_state);
  RUN_TEST(custom_provider_request_handles_reject_raw_null_handles);
  RUN_TEST(resource_provider_command_copies_cross_thread_descriptor);
  RUN_TEST(releasing_a_claimed_request_without_a_response_fails_it);
  RUN_TEST(a_refused_answer_fails_its_request);
  RUN_TEST(a_request_completed_inside_its_callback_consumes_its_handle);
  RUN_TEST(a_released_request_does_not_hold_its_runtime_open);
  RUN_TEST(a_held_request_does_not_hold_its_runtime_open);
  RUN_TEST(unsupported_style_url_scheme_names_scheme_and_url);
  RUN_TEST(unsupported_style_url_diagnostic_redacts_credentials);
  RUN_TEST(unsupported_style_url_names_declining_provider);
  RUN_TEST(a_cancellation_completes_when_the_map_discards_its_request);
  RUN_TEST(a_late_cancellation_completes_at_once);
  RUN_TEST(a_cancellation_completes_with_false_once_the_request_is_answered);
  RUN_TEST(a_pmtiles_request_carries_its_byte_range);
  RUN_TEST(a_tile_answer_decides_whether_the_map_renders);
  RUN_TEST(a_style_error_reaches_the_loading_failure);
  RUN_TEST(a_not_modified_answer_delivers_the_cached_style);
  RUN_TEST(a_usable_cached_style_loads_before_the_provider_answers);
}
