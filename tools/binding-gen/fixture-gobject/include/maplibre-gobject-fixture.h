/* The fixture's test hooks, which src/lib.rs implements. */

#pragma once

#include "maplibre-gobject.h"

G_BEGIN_DECLS

/**
 * maplibre_fixture_send_events:
 * @runtime: a runtime
 * @count: how many events to send
 *
 * Sends @count events to the runtime's event handler from another thread, as
 * the library sends its own: the region of each is its index, and its message
 * "event <index>".
 */
void maplibre_fixture_send_events(MapLibreRuntime* runtime, guint count);

G_END_DECLS
