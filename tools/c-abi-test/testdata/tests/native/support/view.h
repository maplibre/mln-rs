#ifndef MLN_NATIVE_TESTS_VIEW_H
#define MLN_NATIVE_TESTS_VIEW_H

#include "maplibre_rpc.h"

static inline mln_msg_option_map_view mln_test_saved_view(
  const mln_msg_map_view* view
) {
  if (!view) return (mln_msg_option_map_view){0};
  return (mln_msg_option_map_view){.present = true, .value = *view};
}

static inline mln_status mln_test_project(
  mln_map map, mln_msg_project_coordinates query,
  mln_msg_projected_point* points, mln_diagnostic* diagnostic
) {
  mln_rpc_client client = {0};
  mln_wire_sequence result;
  mln_status status =
    mln_rpc_pixels_for_lat_lngs(&client, map, query, &result, diagnostic);
  if (status == MLN_STATUS_OK) {
    if (result.count != query.coordinates.count)
      status = MLN_STATUS_NATIVE_ERROR;
    for (size_t i = 0; status == MLN_STATUS_OK && i < result.count; ++i) {
      if (!mln_wire_read_projected_point(&result.items, &points[i]))
        status = MLN_STATUS_NATIVE_ERROR;
    }
  }
  mln_rpc_close(&client);
  return status;
}

static inline mln_status mln_test_unproject(
  mln_map map, mln_msg_unproject_pixels query,
  mln_msg_wire_lat_lng* coordinates, mln_diagnostic* diagnostic
) {
  mln_rpc_client client = {0};
  mln_wire_sequence result;
  mln_status status =
    mln_rpc_lat_lngs_for_pixels(&client, map, query, &result, diagnostic);
  if (status == MLN_STATUS_OK) {
    if (result.count != query.points.count) status = MLN_STATUS_NATIVE_ERROR;
    for (size_t i = 0; status == MLN_STATUS_OK && i < result.count; ++i) {
      if (!mln_wire_read_wire_lat_lng(&result.items, &coordinates[i]))
        status = MLN_STATUS_NATIVE_ERROR;
    }
  }
  mln_rpc_close(&client);
  return status;
}

static inline mln_status mln_test_location(
  mln_map map, mln_msg_location_query query, mln_msg_location_info* result,
  mln_diagnostic* diagnostic
) {
  mln_rpc_client client = {0};
  const mln_status status =
    mln_rpc_location_info(&client, map, query, result, diagnostic);
  mln_rpc_close(&client);
  return status;
}
#endif
