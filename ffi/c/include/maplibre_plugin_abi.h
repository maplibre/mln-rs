/**
 * @file maplibre_plugin_abi.h
 * Standalone memory-isolated Plugin ABI for native (C/C++/Rust/Zig) and
 * separately compiled WebAssembly (`wasm32-unknown-unknown`) plugins.
 *
 * This header is NOT included by `maplibre_native_c.h` so managed host binding
 * generators skip it. Hosts load compiled plugins through
 * the `load_plugin` RPC or a linked entry point via
 * `mln_registry_load_entry()`.
 *
 * ## Memory-isolation model
 *
 * Every host call and guest invocation crosses the boundary through a single
 * symmetric RPC signature carrying:
 * - `opcode` (`uint32_t`): operation identifier (`MLN_PLUGIN_HOST_OP_*` or
 *   `MLN_PLUGIN_GUEST_OP_*`).
 * - `handle` (`uint64_t`): opaque integer handle (host-owned or guest-owned
 *   depending on the opcode; `0` when unused).
 * - `request` (`mln_buffer_view`): one `mln_wire` value. Handles in a message
 *   are unsigned varints. An empty message encodes the unit value.
 * - `payload` (`mln_buffer_view`): optional raw bulk byte slice (vertex/index
 *   buffers, RGBA pixels, packed `double` coordinate pairs, raw resource file
 *   bytes, etc.; on native registration calls,
 * `mln_plugin_registration_callbacks`).
 * - `out_reply` (`const mln_plugin_reply_writer*`): optional writer receiving
 *   `(reply, payload)` bytes valid for the duration of the `write()` call.
 * - `out_diagnostic` (`mln_diagnostic*`): optional UTF-8 error message buffer.
 *
 * No cross-memory raw pointers appear in wire messages. Native GPU handles
 * inside `mln_plugin_lend_parameters` are passed as `uint64_t` addresses (and
 * browser GPU objects as `mln_web_object` IDs).
 *
 * ## WebAssembly (`wasm32-unknown-unknown`) plugin contract
 *
 * A separately compiled `.wasm` plugin module loaded via
 * the `load_plugin` RPC imports one host function and exports
 * five symbols:
 *
 * ### Import (module `"mln_plugin_host"`)
 * ```text
 * host_call(
 *   opcode: u32,
 *   handle: u64,
 *   req_ptr: u32,
 *   req_len: u32,
 *   payload_ptr: u32,
 *   payload_len: u32,
 *   out_meta_ptr: u32
 * ) -> i32   // mln_status
 * ```
 *
 * ### Exports
 * - `memory`: the plugin's linear memory.
 * - `mln_plugin_alloc(size: u32, align: u32) -> u32`: allocates `size` bytes
 *   aligned to `align` (always a power of two; `0` on failure).
 * - `mln_plugin_free(ptr: u32, size: u32, align: u32)`: frees a buffer
 *   previously returned by `mln_plugin_alloc` with the same `size` and `align`.
 * - `mln_plugin_entry(abi_version: u32, config_ptr: u32, config_len: u32,
 *   out_meta_ptr: u32) -> i32`: initializes the plugin and registers its types
 *   via `host_call(MLN_PLUGIN_HOST_OP_REGISTER_*, ...)`.
 * - `mln_plugin_invoke(opcode: u32, handle: u64, req_ptr: u32, req_len: u32,
 *   payload_ptr: u32, payload_len: u32, out_meta_ptr: u32) -> i32`: handles
 *   host-to-guest callbacks (`MLN_PLUGIN_GUEST_OP_*`).
 *
 * ### Wasm output buffer protocol (`out_meta_ptr`)
 * When non-zero, `out_meta_ptr` points to a 24-byte `mln_plugin_wasm_output`
 * struct in the plugin's linear memory, zero-initialized by the caller.
 * - For `host_call`: the host allocates any non-empty `reply`, `payload`, or
 *   `diag` UTF-8 error message inside the plugin via `mln_plugin_alloc(len,
 * 8)`, copies the bytes, and writes `(ptr, len)` into `out_meta_ptr`. The
 * plugin frees any non-zero output pointers with `mln_plugin_free(ptr, len,
 * 8)`.
 * - For `mln_plugin_entry` and `mln_plugin_invoke`: the host allocates inputs
 *   and `out_meta_ptr` via `mln_plugin_alloc(len, 8)`. The plugin allocates any
 *   non-empty `reply`, `payload`, or `diag` with `align = 8` (compatible with
 *   `mln_plugin_free(ptr, len, 8)`) and writes `(ptr, len)` into
 * `out_meta_ptr`. After reading them, the host frees all input and non-zero
 * output buffers via `mln_plugin_free(ptr, len, 8)`.
 * - On Wasm, `MLN_PLUGIN_HOST_OP_REGISTER_*` passes an empty `payload`; the
 *   host dispatches all callbacks for `registration_id` through the module's
 *   exported `mln_plugin_invoke` and releases registrations with
 *   `MLN_PLUGIN_GUEST_OP_RELEASE_REGISTRATION`.
 */

#ifndef MAPLIBRE_PLUGIN_ABI_H
#define MAPLIBRE_PLUGIN_ABI_H

#ifndef __cplusplus
#include <stdbool.h>
#endif

#include <stddef.h>
#include <stdint.h>

#include "maplibre_native_c/base.h"  // IWYU pragma: export
#include "maplibre_native_c/web.h"   // IWYU pragma: export
#include "maplibre_wire.h"

#ifdef __cplusplus
extern "C" {
#endif

// NOLINTBEGIN(modernize-use-using,modernize-use-trailing-return-type)

/** Plugin ABI epoch passed in `mln_plugin_host.abi_version`. It stays at zero
 * until we guarantee ABI compatibility across releases. */
#define MLN_PLUGIN_ABI_VERSION 0u

/** Default exported entry symbol for dynamically loaded native plugins. */
#define MLN_PLUGIN_DEFAULT_SYMBOL "mln_plugin_entry"

/** Coordinate extent of one tile along each axis (`[0,
 * MLN_PLUGIN_TILE_EXTENT]`). */
#define MLN_PLUGIN_TILE_EXTENT 8192

/** Required alignment for all Wasm plugin ABI buffers
 * (`mln_plugin_alloc`/`free`). */
/**
 * Sentinel `target_handle` (`Some(0)` in the wire encoding) selecting the
 * layer's depth-only shadow-caster draw group for push and set-block
 * commands. A shadow group cannot be composited.
 */
#define MLN_PLUGIN_SHADOW_DRAW_GROUP 0ull

#define MLN_PLUGIN_WASM_BUFFER_ALIGN 8u

/* -------------------------------------------------------------------------
 * Memory-isolated transport
 * ------------------------------------------------------------------------- */

/**
 * Synchronous output writer for returning `(reply, payload)` bytes from a
 * host call or guest invocation without transferring allocator ownership.
 *
 * Lifetimes:
 * `reply` and `payload` only need to stay valid until `write()` returns; the
 * receiver copies whatever it keeps.
 */
typedef struct mln_plugin_reply_writer {
  void* context;
  mln_status (*write)(
    void* context, mln_buffer_view reply, mln_buffer_view payload
  );
} mln_plugin_reply_writer;

/**
 * Guest-to-host RPC entry point.
 *
 * `out_reply` and `out_diagnostic` may be null when the caller does not expect
 * a reply or diagnostic message.
 */
typedef mln_status (*mln_plugin_host_call_fn)(
  void* host_context, uint32_t opcode, uint64_t handle, mln_buffer_view request,
  mln_buffer_view payload, const mln_plugin_reply_writer* out_reply,
  mln_diagnostic* out_diagnostic
);

#ifndef MLN_PLUGIN_ENTRY_TYPES_DEFINED
#define MLN_PLUGIN_ENTRY_TYPES_DEFINED
typedef struct mln_plugin_host mln_plugin_host;

/**
 * Native plugin entry point invoked once per load.
 */
typedef mln_status (*mln_plugin_entry_fn)(
  const mln_plugin_host* host, void* user_data, mln_buffer_view config,
  mln_diagnostic* out_diagnostic
);
#endif

/**
 * Host dispatch table passed to `mln_plugin_entry_fn`.
 *
 * Lifetimes:
 * `host->context` and `host->call` remain valid for the lifetime of every
 * registration created during `mln_plugin_entry_fn`, so plugins may copy the
 * `mln_plugin_host` struct by value and invoke `host.call(host.context, ...)`
 * from later callbacks on any thread allowed by the opcode.
 */
struct mln_plugin_host {
  uint32_t size;
  uint32_t abi_version;
  void* context;
  mln_plugin_host_call_fn call;
};

/**
 * Host-to-guest RPC callback invoked by the host for registered layers,
 * expression functions, projections, style members, and
 * after-GPU cleanup notifications.
 *
 * Return `MLN_STATUS_UNSUPPORTED` for optional guest opcodes that a plugin does
 * not implement; the host applies the default no-op behavior.
 */
typedef mln_status (*mln_plugin_invoke_fn)(
  void* plugin_data, uint32_t opcode, uint64_t handle, mln_buffer_view request,
  mln_buffer_view payload, const mln_plugin_reply_writer* out_reply,
  mln_diagnostic* out_diagnostic
);

/**
 * Native callback descriptor passed in `payload` to
 * `MLN_PLUGIN_HOST_OP_REGISTER_*` calls.
 *
 * On WebAssembly, `payload` is empty and the host routes all callbacks through
 * the module's exported `mln_plugin_invoke`.
 *
 * Lifetimes:
 * On `MLN_STATUS_OK`, the host takes ownership of `user_data` and calls
 * `release_user_data` (if non-null) once after all owners drop. On error, the
 * plugin retains ownership and `release_user_data` is not called.
 */
typedef struct mln_plugin_registration_callbacks {
  uint32_t size;
  /** Reserved; must be 0. */
  uint32_t flags;
  mln_plugin_invoke_fn invoke;
  void* user_data;
  mln_user_data_release release_user_data;
} mln_plugin_registration_callbacks;

/**
 * Output metadata struct located at `out_meta_ptr` in linear memory for the
 * WebAssembly (`wasm32-unknown-unknown`) plugin transport.
 */
typedef struct mln_plugin_wasm_output {
  uint32_t reply_ptr;
  uint32_t reply_len;
  uint32_t payload_ptr;
  uint32_t payload_len;
  uint32_t diag_ptr;
  uint32_t diag_len;
} mln_plugin_wasm_output;

#include "maplibre_plugin_ops.h"

/* -------------------------------------------------------------------------
 * Native callbacks. The GPU descriptor in the lend payload is borrowed for
 * the duration of the callback. Encode requests and replies with mln_wire.
 * ------------------------------------------------------------------------- */

/** Render passes a layer draws in (bitmask). */
typedef enum mln_plugin_render_pass_flag : uint32_t {
  MLN_PLUGIN_RENDER_PASS_NONE = 0u,
  MLN_PLUGIN_RENDER_PASS_OPAQUE = 1u << 0u,
  MLN_PLUGIN_RENDER_PASS_TRANSLUCENT = 1u << 1u,
} mln_plugin_render_pass_flag;

/** Translate anchor or pitch alignment frame of reference. */
typedef enum mln_plugin_alignment : uint32_t {
  MLN_PLUGIN_ALIGNMENT_MAP = 0u,
  MLN_PLUGIN_ALIGNMENT_VIEWPORT = 1u,
} mln_plugin_alignment;

/** How a placing layer's collision items test against other placed items. */
typedef enum mln_plugin_overlap_mode : uint32_t {
  MLN_PLUGIN_OVERLAP_NEVER = 0u,
  MLN_PLUGIN_OVERLAP_ALWAYS = 1u,
  MLN_PLUGIN_OVERLAP_COOPERATIVE = 2u,
} mln_plugin_overlap_mode;

/** How a layer blends with what is drawn below it. */
typedef enum mln_plugin_layer_blend : uint32_t {
  MLN_PLUGIN_LAYER_BLEND_NORMAL = 0u,
  MLN_PLUGIN_LAYER_BLEND_MULTIPLY = 1u,
  MLN_PLUGIN_LAYER_BLEND_SCREEN = 2u,
  MLN_PLUGIN_LAYER_BLEND_OVERLAY = 3u,
  MLN_PLUGIN_LAYER_BLEND_DARKEN = 4u,
  MLN_PLUGIN_LAYER_BLEND_LIGHTEN = 5u,
  MLN_PLUGIN_LAYER_BLEND_COLOR_DODGE = 6u,
  MLN_PLUGIN_LAYER_BLEND_COLOR_BURN = 7u,
  MLN_PLUGIN_LAYER_BLEND_HARD_LIGHT = 8u,
  MLN_PLUGIN_LAYER_BLEND_SOFT_LIGHT = 9u,
  MLN_PLUGIN_LAYER_BLEND_DIFFERENCE = 10u,
  MLN_PLUGIN_LAYER_BLEND_EXCLUSION = 11u,
  MLN_PLUGIN_LAYER_BLEND_HUE = 12u,
  MLN_PLUGIN_LAYER_BLEND_SATURATION = 13u,
  MLN_PLUGIN_LAYER_BLEND_COLOR = 14u,
  MLN_PLUGIN_LAYER_BLEND_LUMINOSITY = 15u,
  MLN_PLUGIN_LAYER_BLEND_PLUS_LIGHTER = 16u,
} mln_plugin_layer_blend;

/** When in a frame the renderer lends raw backend GPU commands to a layer. */
typedef enum mln_plugin_lend_at : uint32_t {
  /** Outside the map's render pass, before passes begin (prerender). */
  MLN_PLUGIN_LEND_AT_BEFORE_PASSES = 0u,
  /** Inside the map's translucent render pass, at the layer's place. */
  MLN_PLUGIN_LEND_AT_PASS = 1u,
} mln_plugin_lend_at;

/** How the GPU work waited on by `MLN_PLUGIN_HOST_OP_AFTER_GPU_PUSH` ended. */
typedef enum mln_plugin_gpu_end : uint32_t {
  /** The GPU finished the renderer's work; GPU objects can be destroyed. */
  MLN_PLUGIN_GPU_END_COMPLETED = 0u,
  /** The renderer's graphics objects were lost; forget without destroying. */
  MLN_PLUGIN_GPU_END_CONTEXT_LOST = 1u,
} mln_plugin_gpu_end;

/** Per-frame placement parameters embedded in `mln_plugin_evaluation_result`.
 */
typedef struct mln_plugin_placement_params {
  mln_plugin_overlap_mode overlap;
  float translate_x;
  float translate_y;
  mln_plugin_alignment translate_anchor;
  /** Uniform scale applied to each item's collision box (0 defaults to 1). */
  float box_scale;
  bool ignore_placement;
  bool pitch_with_map;
  bool rotate_with_map;
} mln_plugin_placement_params;

/** Local input for mln_plugin_write_evaluation(). Zero-initialize and set
 * passes. */
typedef struct mln_plugin_evaluation_result {
  /**
   * Bitmask of `mln_plugin_render_pass_flag`. Any other bit fails the
   * evaluation, and the layer draws nothing in that frame.
   */
  uint32_t passes;
  /** Relative delay in nanoseconds from the frame's time point. */
  uint64_t repaint_after_ns;
  float solid_color_r;
  float solid_color_g;
  float solid_color_b;
  float solid_color_a;
  bool has_solid_color;
  bool drapes_by_bearing;
  bool drapes_by_zoom;
  bool needs_repaint;
  bool has_repaint_after;
  bool reads_collision_shapes;
  /**
   * The layer's `mln_plugin_layer_blend`.
   * With any other value, the layer isn't drawn that frame.
   */
  mln_plugin_layer_blend blend;
  bool has_placement;
  bool casts_shadow;
  mln_plugin_placement_params placement;
} mln_plugin_evaluation_result;

/** Append a layer evaluation reply to a reusable writer. Reset length before
 * each reply and free the writer's data when the plugin is finished. */
static inline bool mln_plugin_write_evaluation(
  mln_rpc_client* writer, const mln_plugin_evaluation_result* value
) {
  if (
    !mln_wire_write_u64(writer, value->passes) ||
    !mln_wire_write_u64(writer, value->has_solid_color)
  )
    return false;
  if (
    value->has_solid_color &&
    (!mln_wire_write_f32(writer, value->solid_color_r) ||
     !mln_wire_write_f32(writer, value->solid_color_g) ||
     !mln_wire_write_f32(writer, value->solid_color_b) ||
     !mln_wire_write_f32(writer, value->solid_color_a))
  )
    return false;
  if (
    !mln_wire_write_u64(writer, value->drapes_by_bearing) ||
    !mln_wire_write_u64(writer, value->drapes_by_zoom) ||
    !mln_wire_write_u64(writer, value->needs_repaint) ||
    !mln_wire_write_u64(writer, value->has_repaint_after) ||
    (value->has_repaint_after &&
     !mln_wire_write_u64(writer, value->repaint_after_ns)) ||
    !mln_wire_write_u64(writer, value->reads_collision_shapes) ||
    !mln_wire_write_u64(writer, value->blend) ||
    !mln_wire_write_u64(writer, value->casts_shadow) ||
    !mln_wire_write_u64(writer, value->has_placement)
  )
    return false;
  if (!value->has_placement) return true;
  const mln_plugin_placement_params* placement = &value->placement;
  return mln_wire_write_u64(writer, placement->overlap) &&
         mln_wire_write_u64(writer, placement->ignore_placement) &&
         mln_wire_write_u64(writer, placement->pitch_with_map) &&
         mln_wire_write_u64(writer, placement->rotate_with_map) &&
         mln_wire_write_f32(writer, placement->translate_x) &&
         mln_wire_write_f32(writer, placement->translate_y) &&
         mln_wire_write_u64(writer, placement->translate_anchor) &&
         mln_wire_write_f32(writer, placement->box_scale);
}

/**
 * Frame camera, projection, and attachment dimensions during a lent GPU
 * callback (208 bytes, flat POD).
 */
typedef struct mln_plugin_lend_frame {
  double center_latitude;
  double center_longitude;
  double zoom;
  double bearing_deg;
  double pitch_deg;
  /** Column-major 4x4 world-to-clip projection matrix. */
  double projection_matrix[16];
  double near_distance;
  double far_distance;
  double far_depth;
  /** Attachment width in physical pixels. */
  uint32_t width;
  /** Attachment height in physical pixels. */
  uint32_t height;
  /** Non-zero when clip depth runs `[0, 1]`; zero when `[-1, 1]`. */
  uint8_t clip_depth_zero_to_one;
  /** Non-zero when the frame draws as a globe. */
  uint8_t globe;
  uint8_t _reserved[6];
} mln_plugin_lend_frame;

/** Vulkan device and queue handles as raw `uint64_t` addresses (56 bytes). */
typedef struct mln_plugin_vulkan_context {
  /** `VkInstance` pointer cast to `uint64_t`. */
  uint64_t instance;
  /** `VkPhysicalDevice` pointer cast to `uint64_t`. */
  uint64_t physical_device;
  /** `VkDevice` pointer cast to `uint64_t`. */
  uint64_t device;
  /** `VkQueue` pointer cast to `uint64_t`. */
  uint64_t graphics_queue;
  /** `PFN_vkGetInstanceProcAddr` cast to `uint64_t`, or 0. */
  uint64_t get_instance_proc_addr;
  /** `PFN_vkGetDeviceProcAddr` cast to `uint64_t`, or 0. */
  uint64_t get_device_proc_addr;
  uint32_t graphics_queue_family_index;
  uint32_t _reserved;
} mln_plugin_vulkan_context;

/** Metal command buffer lent before passes begin (8 bytes). */
typedef struct mln_plugin_metal_encoder {
  /** `id<MTLCommandBuffer>` pointer cast to `uint64_t`. */
  uint64_t command_buffer;
} mln_plugin_metal_encoder;

/** Vulkan command buffer lent before passes begin (64 bytes). */
typedef struct mln_plugin_vulkan_encoder {
  mln_plugin_vulkan_context context;
  /** `VkCommandBuffer` pointer cast to `uint64_t`. */
  uint64_t command_buffer;
} mln_plugin_vulkan_encoder;

/** Direct3D 12 device and command list lent before passes begin (16 bytes). */
typedef struct mln_plugin_d3d12_encoder {
  /** `ID3D12Device*` cast to `uint64_t`. */
  uint64_t device;
  /** `ID3D12GraphicsCommandList*` cast to `uint64_t`. */
  uint64_t command_list;
} mln_plugin_d3d12_encoder;

/** OpenGL or WebGL2 context lent before passes begin (8 bytes). */
typedef struct mln_plugin_open_gl_encoder {
  /** On the web, the session's `WebGL2RenderingContext`; 0 on native. */
  mln_web_object web_context;
  uint32_t _reserved;
} mln_plugin_open_gl_encoder;

/** WebGPU device and command encoder lent before passes begin (8 bytes). */
typedef struct mln_plugin_web_gpu_encoder {
  mln_web_object device;
  mln_web_object encoder;
} mln_plugin_web_gpu_encoder;

/** Backend-specific encoder payload for `MLN_PLUGIN_LEND_AT_BEFORE_PASSES` (64
 * bytes). */
typedef union mln_plugin_lend_encoder_data {
  mln_plugin_metal_encoder metal;
  mln_plugin_vulkan_encoder vulkan;
  mln_plugin_open_gl_encoder open_gl;
  mln_plugin_web_gpu_encoder web_gpu;
  mln_plugin_d3d12_encoder d3d12;
} mln_plugin_lend_encoder_data;

/** Metal render pass lent at the layer's place (48 bytes). */
typedef struct mln_plugin_metal_pass {
  /** `id<MTLRenderCommandEncoder>` pointer cast to `uint64_t`. */
  uint64_t encoder;
  /** `id<MTLCommandBuffer>` pointer cast to `uint64_t`. */
  uint64_t command_buffer;
  /** `MTLPixelFormat` of the color attachment. */
  uint64_t color_format;
  /** `MTLPixelFormat` of the depth attachment, or `MTLPixelFormatInvalid`. */
  uint64_t depth_format;
  /** `MTLPixelFormat` of the stencil attachment, or `MTLPixelFormatInvalid`. */
  uint64_t stencil_format;
  uint32_t sample_count;
  uint32_t _reserved;
} mln_plugin_metal_pass;

/** Vulkan render pass lent at the layer's place (88 bytes). */
typedef struct mln_plugin_vulkan_pass {
  mln_plugin_vulkan_context context;
  /** `VkCommandBuffer` pointer cast to `uint64_t`. */
  uint64_t command_buffer;
  /** `VkRenderPass` non-dispatchable handle. */
  uint64_t render_pass;
  uint32_t subpass;
  uint32_t sample_count;
  /** `VkFormat` of the color attachment. */
  uint32_t color_format;
  /** `VkFormat` of the depth-stencil attachment, or `VK_FORMAT_UNDEFINED`. */
  uint32_t depth_stencil_format;
} mln_plugin_vulkan_pass;

/** Direct3D 12 render pass lent at the layer's place (48 bytes). */
typedef struct mln_plugin_d3d12_pass {
  /** `ID3D12Device*` cast to `uint64_t`. */
  uint64_t device;
  /** `ID3D12GraphicsCommandList*` cast to `uint64_t`. */
  uint64_t command_list;
  /** `D3D12_CPU_DESCRIPTOR_HANDLE` of the render target view. */
  uint64_t render_target_view;
  /** `D3D12_CPU_DESCRIPTOR_HANDLE` of the depth-stencil view, or 0. */
  uint64_t depth_stencil_view;
  /** `DXGI_FORMAT` of the color attachment. */
  uint32_t color_format;
  /** `DXGI_FORMAT` of the depth-stencil attachment, or `DXGI_FORMAT_UNKNOWN`.
   */
  uint32_t depth_stencil_format;
  /** MSAA sample count of the render target (1 for single-sampled). */
  uint32_t sample_count;
  uint32_t _reserved;
} mln_plugin_d3d12_pass;

/** OpenGL or WebGL2 framebuffer lent at the layer's place (16 bytes). */
typedef struct mln_plugin_open_gl_pass {
  /** Native GL framebuffer name (0 for default); always 0 on the web. */
  uint32_t framebuffer;
  /** On the web, the session's `WebGL2RenderingContext`; 0 on native. */
  mln_web_object web_context;
  /** On the web, the bound `WebGLFramebuffer` (0 for default); 0 on native. */
  mln_web_object web_framebuffer;
  uint32_t _reserved;
} mln_plugin_open_gl_pass;

/** WebGPU render pass lent at the layer's place (80 bytes). */
typedef struct mln_plugin_web_gpu_pass {
  mln_web_object device;
  mln_web_object encoder;
  uint32_t sample_count;
  uint32_t _reserved;
  /** NUL-terminated UTF-8 `GPUTextureFormat` of the color attachment. */
  char color_format[32];
  /** NUL-terminated UTF-8 `GPUTextureFormat` of the depth-stencil attachment,
   * or `""`. */
  char depth_stencil_format[32];
} mln_plugin_web_gpu_pass;

/** Backend-specific pass payload for `MLN_PLUGIN_LEND_AT_PASS` (88 bytes). */
typedef union mln_plugin_lend_pass_data {
  mln_plugin_metal_pass metal;
  mln_plugin_vulkan_pass vulkan;
  mln_plugin_open_gl_pass open_gl;
  mln_plugin_web_gpu_pass web_gpu;
  mln_plugin_d3d12_pass d3d12;
} mln_plugin_lend_pass_data;

/** Parameters for `MLN_PLUGIN_LEND_AT_BEFORE_PASSES` (72 bytes). */
typedef struct mln_plugin_lend_before_passes {
  mln_render_backend backend;
  uint32_t _reserved;
  mln_plugin_lend_encoder_data encoder;
} mln_plugin_lend_before_passes;

/** Parameters for `MLN_PLUGIN_LEND_AT_PASS` (104 bytes). */
typedef struct mln_plugin_lend_pass {
  mln_render_backend backend;
  uint32_t _reserved;
  double layer_depth;
  mln_plugin_lend_pass_data pass;
} mln_plugin_lend_pass;

/** Stage-specific payload for `mln_plugin_lend_parameters`, tagged by `at` (104
 * bytes). */
typedef union mln_plugin_lend_data {
  mln_plugin_lend_before_passes before_passes;
  mln_plugin_lend_pass pass;
} mln_plugin_lend_data;

/**
 * Native graphics descriptor passed as `payload` to
 * `MLN_PLUGIN_GUEST_OP_LAYER_LEND` (328 bytes).
 */
typedef struct mln_plugin_lend_parameters {
  uint32_t size;
  mln_plugin_lend_at at;
  /**
   * Borrowed after-GPU queue handle for `MLN_PLUGIN_HOST_OP_AFTER_GPU_*`, or 0
   * when unavailable.
   */
  uint64_t after_gpu;
  mln_plugin_lend_frame frame;
  mln_plugin_lend_data data;
} mln_plugin_lend_parameters;

/**
 * Register a native frame layer with no style properties. On success the
 * host owns the callback registration. The name is borrowed for this call.
 */
static inline mln_status mln_plugin_register_frame_layer(
  const mln_plugin_host* host, mln_buffer_view name,
  const mln_plugin_registration_callbacks* callbacks, mln_diagnostic* diagnostic
) {
  mln_rpc_client writer;
  memset(&writer, 0, sizeof(writer));
  // Frame input, tile order by ID, flat terrain, no volume, no properties,
  // no content elevation, image reads or placement.
  const uint8_t defaults[8] = {0};
  if (
    !mln_wire_write_string(&writer, name) ||
    !mln_wire_append(&writer, defaults, sizeof(defaults))
  ) {
    free(writer.data);
    return MLN_STATUS_INVALID_ARGUMENT;
  }
  const mln_buffer_view request = {writer.data, writer.length};
  const mln_buffer_view payload = {
    callbacks, callbacks ? sizeof(*callbacks) : 0
  };
  const mln_status status = host->call(
    host->context, MLN_PLUGIN_HOST_OP_REGISTER_LAYER, 0, request, payload, NULL,
    diagnostic
  );
  free(writer.data);
  return status;
}

/**
 * Reads the borrowed draws handle at the start of the `mln_wire` request for
 * `MLN_PLUGIN_GUEST_OP_LAYER_PREPARE`. A layer that only lends the GPU can
 * ignore the remainder of the frame snapshot. Returns zero for a missing,
 * truncated or overflowing varint.
 */
static inline uint64_t mln_plugin_prepare_draws(mln_buffer_view request) {
  mln_wire_reader reader = {(const uint8_t*)request.data, request.size};
  uint64_t draws;
  return reader.data && mln_wire_read_u64(&reader, &draws) ? draws : 0;
}

// NOLINTEND(modernize-use-using,modernize-use-trailing-return-type)

#ifdef __cplusplus
}
#endif

#endif  // MAPLIBRE_PLUGIN_ABI_H
