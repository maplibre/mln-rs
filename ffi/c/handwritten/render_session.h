#include "render_target.h"

/**
 * Attaches a render session that renders the map into `target`.
 *
 * The session renders on `device`. When `device` is null, the session creates
 * a device with the default options, and releases it when the session ends.
 *
 * Returns:
 * - MLN_STATUS_INVALID_ARGUMENT when a borrowed ring has depth textures, but
 *   not one for each of its textures.
 * - MLN_STATUS_INVALID_STATE when the map already has a render session, or a
 *   window is minimized or has no client area.
 * - MLN_STATUS_UNSUPPORTED when the device's
 *   mln_gpu_device_capabilities.target_kinds lacks the target's kind, or, for
 *   a null `device`, when no backend of this build renders to it, when
 *   `options` sets `keep_depth` for a target other than an exported ring, or
 *   when a borrowed ring's depth format isn't one of the device's
 *   mln_gpu_device_capabilities.depth_stencil_formats.
 *
 * Completes with:
 * - MLN_STATUS_INVALID_STATE when a window was minimized or had no client
 *   area when the attach ran.
 * - MLN_STATUS_UNSUPPORTED when the GPU or the graphics driver can't present
 *   to the window.
 * - MLN_STATUS_NATIVE_ERROR when `device` is null and the platform can't
 *   create a device, or when the library can't create its graphics context or
 *   present to the window.
 */
MLN_BINDING("execution=lifecycle")
MLN_API mln_status mln_map_attach(
  mln_map map, const mln_render_target* target,
  mln_gpu_device device MLN_BINDING("nullable=true"),
  const mln_render_session_attach_options* options,
  mln_render_session* out_session MLN_BINDING("direction=out"),
  const mln_completion* completion, mln_diagnostic* out_diagnostic
) MLN_NOEXCEPT;

/**
 * Replaces the window, surface, or borrowed ring that the session renders to,
 * and resizes the map to it.
 *
 * Use it to give the session a target again after
 * mln_render_session_release_target(), to move it to another window or
 * surface, or to give a borrowed ring new textures, such as of a new size. The
 * session renders to `target` with the device that it attached with. Once the
 * replacement completes, the session no longer uses the old target. A
 * borrowed ring takes only a ring of the kind it attached with, with as many
 * textures, with depth textures only when it attached with them, and with the
 * same formats, final layouts, and owner. Release every acquired frame of a
 * borrowed ring first. For a borrowed ring, the replacement completes with an
 * mln_gpu_sync: wait for it before you reuse or destroy the textures that the
 * new ring doesn't have, as mln_render_session_release_target() says. When it
 * lets go of no textures, such as after a release, the sync is
 * MLN_GPU_SYNC_KIND_CPU_COMPLETE. For another target, the completion has no
 * value.
 *
 * Returns:
 * - MLN_STATUS_INVALID_ARGUMENT when a borrowed ring gets more or fewer
 *   textures than it attached with, or depth textures but not one for each
 *   texture.
 * - MLN_STATUS_INVALID_STATE when a window is minimized or has no client
 *   area, or while you hold one of a borrowed ring's acquired frames.
 * - MLN_STATUS_UNSUPPORTED when the session renders offscreen or into an
 *   exported ring, when `target` is offscreen or an exported ring, when a
 *   session that presents gets a borrowed ring or a borrowed ring gets
 *   anything else, or when no backend of this build renders to the target's
 *   kind. An exported ring takes a new size from mln_render_session_resize()
 *   instead.
 *
 * Completes with:
 * - MLN_STATUS_INVALID_STATE when a window was minimized or had no client
 *   area when the replacement ran.
 * - MLN_STATUS_UNSUPPORTED when the session's device can't render to
 *   `target`, the new target needs a different color format or pre-rotation
 *   support than the old one, or a borrowed ring's new textures differ from
 *   the old ones in their formats, final layouts, or owner, or in having
 *   depth textures. Attach a new session instead.
 * - MLN_STATUS_NATIVE_ERROR when the library can't render to the new target.
 *
 * Lifetimes:
 * The object that the sync names belongs to the session, as
 * mln_render_session_release_target() says.
 */
MLN_BINDING("execution=operation;result=mln_gpu_sync;nullable=true")
MLN_API mln_status mln_render_session_set_target(
  mln_render_session session, const mln_render_target* target,
  const mln_completion* completion, mln_diagnostic* out_diagnostic
) MLN_NOEXCEPT;

/**
 * Takes the newest rendered frame from the session's texture ring, if one is
 * ready.
 *
 * Older frames that you haven't acquired are dropped, and the session can
 * render over a frame before you acquire it. While you hold a frame in every
 * texture of the ring, new frames wait until you release one. When no frame is
 * ready, it succeeds and writes the null handle.
 *
 * Returns:
 * - MLN_STATUS_UNSUPPORTED when the session lacks
 *   MLN_RENDER_SESSION_CAPABILITY_FLAG_FRAME_ACQUISITION.
 * - MLN_STATUS_TARGET_LOST or MLN_STATUS_NATIVE_ERROR, as
 *   mln_render_session_snapshot.failure reports, when the session has
 *   failed.
 * - MLN_STATUS_INVALID_STATE when you detached, abandoned, released, or
 *   disposed the session.
 */
MLN_API mln_status mln_render_session_acquire_frame(
  mln_render_session session,
  mln_acquired_frame* out_frame MLN_BINDING("direction=out;nullable=true"),
  mln_diagnostic* out_diagnostic
) MLN_NOEXCEPT;

/**
 * Reads the frame result of an acquired frame.
 *
 * It succeeds until you release or discard the frame, whatever the session's
 * state.
 */
MLN_API mln_status mln_acquired_frame_get_result(
  mln_acquired_frame frame,
  mln_render_frame_result* out_result MLN_BINDING("direction=out"),
  mln_diagnostic* out_diagnostic
) MLN_NOEXCEPT;

/**
 * Reads what to wait for before you read an acquired frame's texture.
 *
 * Returns:
 * - MLN_STATUS_TARGET_LOST when the session failed, or you detached, abandoned,
 *   or disposed it.
 *
 * Lifetimes:
 * The object that `out_sync` names belongs to the session. It stays valid until
 * you release or discard the frame, or the session is abandoned or disposed. A
 * view from mln_acquired_frame_view_begin() keeps it valid until
 * mln_acquired_frame_view_end().
 */
MLN_BINDING("view_owner=frame")
MLN_API mln_status mln_acquired_frame_get_producer_sync(
  mln_acquired_frame frame, mln_gpu_sync* out_sync MLN_BINDING("direction=out"),
  mln_diagnostic* out_diagnostic
) MLN_NOEXCEPT;

/**
 * Gives an acquired frame back to the session once you're done reading it.
 *
 * `consumer_completion` says when your GPU work on the texture, and on its
 * depth texture, finishes. Pass MLN_GPU_SYNC_KIND_CPU_COMPLETE when that work
 * has already finished. The session waits for that point before it renders into
 * the textures again. If that wait fails, such as for an OpenGL fence outside
 * the session's share group, the session fails.
 *
 * Returns:
 * - MLN_STATUS_UNSUPPORTED when
 *   mln_render_session_capabilities.consumer_sync_kinds lacks the kind of
 *   `consumer_completion`.
 *
 * Lifetimes:
 * On success, the session takes ownership of a sync file descriptor or an
 * OpenGL fence that `consumer_completion` names.
 */
MLN_API mln_status mln_acquired_frame_release(
  mln_acquired_frame frame, const mln_gpu_sync* consumer_completion,
  mln_diagnostic* out_diagnostic
) MLN_NOEXCEPT;

/**
 * Keeps an acquired frame's texture and sync objects in place while you use
 * them.
 *
 * Until mln_acquired_frame_view_end() ends the view,
 * mln_acquired_frame_release() and mln_render_session_abandon() fail with
 * MLN_STATUS_BUSY.
 *
 * Returns:
 * - MLN_STATUS_TARGET_LOST when the session failed, or you detached, abandoned,
 *   or disposed it.
 *
 * Lifetimes:
 * Pass `out_scope` to mln_acquired_frame_view_end().
 */
MLN_API mln_status mln_acquired_frame_view_begin(
  mln_acquired_frame frame,
  void** out_scope MLN_BINDING("direction=out;kind=context"),
  mln_diagnostic* out_diagnostic
) MLN_NOEXCEPT;

/** Ends a view that mln_acquired_frame_view_begin() began. */
MLN_API void mln_acquired_frame_view_end(
  void* scope MLN_BINDING("kind=context")
) MLN_NOEXCEPT;

/**
 * Runs the session's ready graphics work on your graphics thread.
 *
 * Use it with MLN_RENDER_DRIVER_KIND_CALLER_GRAPHICS_THREAD, and call it from
 * the same thread every time. Call it each time
 * mln_render_session_attach_options.driver_work_wake is called, even while you
 * demand no frames, until a detach, release, or disposal of the session
 * finishes. It returns once no work is ready.
 *
 * It accepts a released or disposed session until that release or disposal
 * finishes.
 *
 * Returns:
 * - MLN_STATUS_BUSY when called while a service of the session already runs on
 *   this thread, from a callback that the service runs.
 */
MLN_BINDING("after_release=true")
MLN_API mln_status mln_render_session_service_driver_work(
  mln_render_session session, mln_diagnostic* out_diagnostic
) MLN_NOEXCEPT;

/**
 * Gives up an acquired frame without saying when your GPU stops reading it.
 *
 * Because your GPU may still read the frame's texture, the session never
 * renders into that texture again, even when mln_render_session_set_target()
 * gives it the texture again, until mln_render_session_release_target()
 * releases the ring. A view that is open on the frame keeps the frame's sync
 * objects in place until it ends.
 */
MLN_API mln_status mln_acquired_frame_discard(
  mln_acquired_frame frame, mln_diagnostic* out_diagnostic
) MLN_NOEXCEPT;
