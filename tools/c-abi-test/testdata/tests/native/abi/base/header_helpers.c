// Header-only helpers for C callers.

#include "support/test_support.h"
#include "maplibre_rpc.h"

static void a_cstr_view_spans_the_text_without_its_null_byte(void) {
  const char* text = "places";
  const mln_buffer_view view = mln_buffer_view_from_cstr(text);
  TEST_ASSERT_EQUAL_PTR(text, view.data);
  TEST_ASSERT_EQUAL_size_t(6, view.size);

  const char* empty = "";
  const mln_buffer_view empty_view = mln_buffer_view_from_cstr(empty);
  TEST_ASSERT_EQUAL_PTR(empty, empty_view.data);
  TEST_ASSERT_EQUAL_size_t(0, empty_view.size);
}

static void a_null_cstr_makes_an_empty_view(void) {
  const mln_buffer_view view = mln_buffer_view_from_cstr(NULL);
  TEST_ASSERT_NULL(view.data);
  TEST_ASSERT_EQUAL_size_t(0, view.size);
}

static void the_headers_declare_the_abi_version_the_library_reports(void) {
  TEST_ASSERT_EQUAL_UINT32(MLN_C_VERSION, mln_c_version());
  TEST_ASSERT_EQUAL_UINT64(MLN_RPC_COMPATIBILITY_ID, mln_rpc_compatibility_id());
}

MLN_TEST_GROUP {
  RUN_TEST(a_cstr_view_spans_the_text_without_its_null_byte);
  RUN_TEST(a_null_cstr_makes_an_empty_view);
  RUN_TEST(the_headers_declare_the_abi_version_the_library_reports);
}
