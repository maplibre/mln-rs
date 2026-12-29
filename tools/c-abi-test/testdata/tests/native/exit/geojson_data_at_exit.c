// A process that exits while a GeoJSON source prepares its data on MapLibre's
// background threads, with newer data waiting behind it.
// See probe.h.

#include "probe.h"

int main(void) {
  probe_start();
  const mln_map map = probe_create_map(probe_create_runtime());
  mln_rpc_client client = {0};
  static probe_latch latch;
  const uint64_t mailbox = probe_mailbox(&latch);
  const mln_buffer_view style = mln_buffer_view_from_cstr(
    "{\"version\":8,\"sources\":{\"points\":{\"type\":\"geojson\",\"data\":"
    "{\"type\":\"FeatureCollection\",\"features\":[]}}},\"layers\":[]}"
  );
  probe_require(
    mln_rpc_set_style_json(&client, map, style, mailbox, 1, NULL),
    "loading a style"
  );
  probe_wait_reply(&client, mailbox, &latch);
  for (int index = 0; index < 10; index += 1) {
    probe_require(
      mln_rpc_set_geo_json_source_data(
        &client, map, mln_buffer_view_from_cstr("points"),
        mln_buffer_view_from_cstr(probe_points_json), 0, 0, NULL
      ),
      "setting GeoJSON data"
    );
  }
  mln_rpc_close(&client);
  return 0;
}
