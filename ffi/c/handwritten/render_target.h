#include "wake.h"

/** The null Vulkan non-dispatchable handle. */
#define MLN_VULKAN_NON_DISPATCHABLE_HANDLE_NULL UINT64_C(0)

/** Options for attaching a render session to a map. */
typedef struct mln_render_session_attach_options {
  uint32_t size;
  /**
   * The thread that runs the session's graphics work, which depends on the
   * target:
   *
   * - MLN_RENDER_DRIVER_KIND_CALLER_GRAPHICS_THREAD for a borrowed ring of
   *   WebGPU textures.
   * - MLN_RENDER_DRIVER_KIND_CORE_WORKER for an offscreen target, a window, a
   *   DirectComposition visual, or an exported ring.
   * - MLN_RENDER_DRIVER_KIND_CALLER_GRAPHICS_THREAD for a XAML
   *   `SwapChainPanel`, on the panel's UI thread.
   * - Either one for a web canvas or a borrowed ring of WebGL2 textures. In a
   *   browser both run on the thread that loaded the library:
   *   MLN_RENDER_DRIVER_KIND_CORE_WORKER in the library's own tasks, and
   *   MLN_RENDER_DRIVER_KIND_CALLER_GRAPHICS_THREAD when you service the
   *   session.
   * - Either one for a Metal layer, a Vulkan surface, an OpenGL surface, or a
   *   borrowed ring of Metal, Vulkan, D3D12, or OpenGL textures. A build may
   *   drive these on MLN_RENDER_DRIVER_KIND_CORE_WORKER only, and fails an
   *   attach with MLN_RENDER_DRIVER_KIND_CALLER_GRAPHICS_THREAD then.
   *
   * An attach with another driver fails with MLN_STATUS_UNSUPPORTED.
   */
  mln_render_driver_kind driver MLN_BINDING("required=true");
  /**
   * The kinds of mln_gpu_sync that you can wait on before you read an acquired
   * frame. The session uses one of them that its target supports. Zero lets the
   * session pick a kind that names no object to wait on.
   */
  mln_gpu_sync_kind_flags producer_sync_kinds;
  /**
   * Called when frame results are waiting for
   * mln_render_session_drain_frame_results(). It isn't called again until a
   * drain takes them.
   */
  mln_wake frame_wake;
  /**
   * Called when the session has something new to draw. Demand a frame at your
   * next display refresh. It isn't called again until you demand a frame, or
   * while the session has no target.
   */
  mln_wake redraw_wake;
  /**
   * Called when a session driven by
   * MLN_RENDER_DRIVER_KIND_CALLER_GRAPHICS_THREAD has work for
   * mln_render_session_service_driver_work(). It isn't called again until a
   * service runs. It's never called on your graphics thread during a service:
   * the service runs the work that comes while it runs, so you can call
   * mln_render_session_service_driver_work() from the wake.
   */
  mln_wake driver_work_wake;
  /**
   * Whether an exported ring keeps the depth and stencil of each frame for
   * you, so that you can draw into the frame depth-tested against the map, as
   * mln_frame_projection says. The getter of the device's API, such as
   * mln_acquired_frame_get_vulkan_texture(), gets a frame's depth texture on
   * the device, and mln_acquired_frame_get_opaque_fd() shares it across APIs
   * when mln_gpu_device_capabilities.depth_export_kinds has the ring's kind.
   * Keeping depth costs memory bandwidth, most on tile-based GPUs. A borrowed
   * ring keeps depth in the textures that you give it instead, and the other
   * targets keep none, so an attach to them with `keep_depth` fails with
   * MLN_STATUS_UNSUPPORTED.
   */
  bool keep_depth;
} mln_render_session_attach_options;
