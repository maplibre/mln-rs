#ifndef MLN_NATIVE_TESTS_CAMERA_H
#define MLN_NATIVE_TESTS_CAMERA_H

#include "maplibre_native_c.h"
#include "maplibre_rpc.h"

#ifdef __cplusplus
extern "C" {
#endif

mln_msg_camera_state mln_test_camera_state(mln_map map);
mln_msg_camera_options mln_test_camera_for(mln_map map, mln_msg_camera_fit fit);

#ifdef __cplusplus
}
#endif

#endif
