/**
 * @file maplibre_native_c/style.h
 * Import a GPU frame for publication to dynamic images and image sources.
 */

#ifndef MAPLIBRE_NATIVE_C_STYLE_H
#define MAPLIBRE_NATIVE_C_STYLE_H

#ifndef __cplusplus
#include <stdbool.h>
#endif

#include <stddef.h>
#include <stdint.h>

#include "base.h"
#include "render_target.h"
#include "web.h"

#ifdef __cplusplus
extern "C" {
#endif

/** An engine-allocated mln_gpu_texture published as a dynamic frame. */
typedef struct mln_gpu_texture_image_frame {
  mln_gpu_texture texture MLN_BINDING("required=true");
} mln_gpu_texture_image_frame;

/** A premultiplied 2D RGBA8Unorm Metal `MTLTexture` on the map's device. */
typedef struct mln_metal_image_frame {
  /** A copyable, single-sample 2D RGBA8Unorm `MTLTexture`. */
  void* texture MLN_BINDING("required=true");
} mln_metal_image_frame;

/**
 * A premultiplied 2D `VK_FORMAT_R8G8B8A8_UNORM` Vulkan `VkImage` on `device`
 * with `VK_IMAGE_USAGE_TRANSFER_SRC_BIT` and row zero at the top.
 */
typedef struct mln_vulkan_image_frame {
  /** The Vulkan mln_gpu_device that owns `image`. */
  mln_gpu_device device MLN_BINDING("required=true");
  /** The `VkImage`. */
  mln_vulkan_non_dispatchable_handle image MLN_BINDING("required=true");
  uint32_t width MLN_BINDING("required=true");
  uint32_t height MLN_BINDING("required=true");
  /**
   * The `VkImageLayout` that `image` is in on entry and returns to after copy.
   * Must not be `VK_IMAGE_LAYOUT_UNDEFINED` (0).
   */
  uint32_t layout MLN_BINDING("required=true");
} mln_vulkan_image_frame;

/**
 * A premultiplied 2D `DXGI_FORMAT_R8G8B8A8_UNORM` D3D12 `ID3D12Resource` on
 * the map's device with row zero at the top.
 */
typedef struct mln_d3d12_image_frame {
  /** The `ID3D12Resource`. */
  void* resource MLN_BINDING("required=true");
  /**
   * The literal `D3D12_RESOURCE_STATES` that `resource` is in on entry and
   * returns to after copy (0 is `D3D12_RESOURCE_STATE_COMMON`).
   */
  uint32_t state MLN_BINDING("required=true");
} mln_d3d12_image_frame;

/**
 * A premultiplied, renderable, single-sample RGBA8 `GL_TEXTURE_2D` in the
 * map's OpenGL share group, with row zero at the top.
 */
typedef struct mln_open_gl_image_frame {
  uint32_t texture MLN_BINDING("required=true;native_object=true");
  uint32_t width MLN_BINDING("required=true");
  uint32_t height MLN_BINDING("required=true");
} mln_open_gl_image_frame;

/**
 * A premultiplied, renderable, single-sample RGBA8 `WebGLTexture` from the
 * map's shared WebGL2 context, with row zero at the top.
 */
typedef struct mln_web_gl_image_frame {
  /** The `WebGLTexture`. */
  mln_web_object texture MLN_BINDING("required=true");
  uint32_t width MLN_BINDING("required=true");
  uint32_t height MLN_BINDING("required=true");
} mln_web_gl_image_frame;

/**
 * A premultiplied, single-sample 2D `rgba8unorm` browser WebGPU `GPUTexture`
 * with `COPY_SRC` usage on `device`.
 */
typedef struct mln_web_gpu_image_frame {
  /** The WebGPU mln_gpu_device that owns `texture`. */
  mln_gpu_device device MLN_BINDING("required=true");
  /** The `GPUTexture`. */
  mln_web_object texture MLN_BINDING("required=true");
} mln_web_gpu_image_frame;

/**
 * A premultiplied RGBA8888 Android `AHardwareBuffer*` with GPU-sampled usage
 * and row zero at the top, consumable on both Vulkan and OpenGL ES without
 * requiring a shared mln_gpu_device.
 */
typedef struct mln_android_hardware_buffer_image_frame {
  /** The `AHardwareBuffer*`, retained by the library for the frame's life. */
  void* buffer MLN_BINDING("required=true");
} mln_android_hardware_buffer_image_frame;

/**
 * A premultiplied RGBA8 (`'RGBA'`) Apple `IOSurfaceRef` with row zero at the
 * top, imported onto the map's Metal device on copy.
 */
typedef struct mln_io_surface_image_frame {
  /** The `IOSurfaceRef`, retained by the library for the frame's life. */
  void* surface MLN_BINDING("required=true");
} mln_io_surface_image_frame;

/** The kind of GPU texture in an mln_gpu_image_frame. */
typedef enum mln_gpu_image_frame_kind : uint32_t {
  MLN_GPU_IMAGE_FRAME_KIND_TEXTURE = 1u,
  MLN_GPU_IMAGE_FRAME_KIND_METAL = 2u,
  MLN_GPU_IMAGE_FRAME_KIND_VULKAN = 3u,
  MLN_GPU_IMAGE_FRAME_KIND_D3D12 = 4u,
  MLN_GPU_IMAGE_FRAME_KIND_OPEN_GL = 5u,
  MLN_GPU_IMAGE_FRAME_KIND_WEB_GL = 6u,
  MLN_GPU_IMAGE_FRAME_KIND_WEB_GPU = 7u,
  MLN_GPU_IMAGE_FRAME_KIND_ANDROID_HARDWARE_BUFFER = 8u,
  MLN_GPU_IMAGE_FRAME_KIND_IO_SURFACE = 9u,
} mln_gpu_image_frame_kind;

/** The texture of each kind that mln_gpu_image_import() accepts. */
typedef union mln_gpu_image_frame_data {
  mln_gpu_texture_image_frame texture
    MLN_BINDING("variant=MLN_GPU_IMAGE_FRAME_KIND_TEXTURE");
  mln_metal_image_frame metal MLN_BINDING(
    "variant=MLN_GPU_IMAGE_FRAME_KIND_METAL;"
    "platforms=ios,macos,tvos,visionos"
  );
  mln_vulkan_image_frame vulkan MLN_BINDING(
    "variant=MLN_GPU_IMAGE_FRAME_KIND_VULKAN;"
    "platforms=android,freebsd,linux,macos,ohos,windows"
  );
  mln_d3d12_image_frame d3d12
    MLN_BINDING("variant=MLN_GPU_IMAGE_FRAME_KIND_D3D12;platforms=windows");
  mln_open_gl_image_frame open_gl
    MLN_BINDING("variant=MLN_GPU_IMAGE_FRAME_KIND_OPEN_GL");
  mln_web_gl_image_frame web_gl
    MLN_BINDING("variant=MLN_GPU_IMAGE_FRAME_KIND_WEB_GL;platforms=web");
  mln_web_gpu_image_frame web_gpu
    MLN_BINDING("variant=MLN_GPU_IMAGE_FRAME_KIND_WEB_GPU;platforms=web");
  mln_android_hardware_buffer_image_frame android_hardware_buffer MLN_BINDING(
    "variant=MLN_GPU_IMAGE_FRAME_KIND_ANDROID_HARDWARE_BUFFER;"
    "platforms=android"
  );
  mln_io_surface_image_frame io_surface MLN_BINDING(
    "variant=MLN_GPU_IMAGE_FRAME_KIND_IO_SURFACE;"
    "platforms=ios,macos,tvos,visionos"
  );
} mln_gpu_image_frame_data;

/**
 * A GPU texture holding frames for one or more dynamic style images and/or
 * image sources, for mln_gpu_image_import().
 */
typedef struct mln_gpu_image_frame {
  uint32_t size;
  mln_gpu_image_frame_kind kind;
  mln_gpu_image_frame_data data MLN_BINDING("tag=kind");
  /**
   * Synchronization the renderer waits on before copying from the texture.
   * Zero (`MLN_GPU_SYNC_CPU_COMPLETE`) or `MLN_GPU_SYNC_QUEUE_ORDER` needs no
   * wait object. Unlike mln_acquired_frame_release(), the library never
   * consumes `ready_sync` objects: it duplicates `MLN_GPU_SYNC_SYNC_FD`
   * descriptors during this call, and the caller keeps any other wait object
   * (such as `MLN_GPU_SYNC_OPEN_GL_FENCE` or timeline semaphore) alive until
   * the GpuImageReleased notice.
   */
  mln_gpu_sync ready_sync;
} mln_gpu_image_frame;

/**
 * Imports one GPU frame for the update_dynamic_images command. Native objects
 * stay on this side of the wire. The command updates all named regions
 * atomically. A style image region must match its registered dimensions.
 *
 * Submit the returned handle once. Dispose of it if submission fails or you
 * skip publication. Keep borrowed native objects and pixels unchanged through
 * disposal or, after successful submission, until the command's mailbox gets
 * GpuImageReleased with this handle. This includes asynchronous rejection,
 * style replacement, and target loss. Submission requires a mailbox.
 * Refused submissions never generate a release notice.
 */
MLN_API mln_status mln_gpu_image_import(
  const mln_gpu_image_frame* frame,
  mln_gpu_image* out_image MLN_BINDING("direction=out"),
  mln_diagnostic* out_diagnostic
) MLN_NOEXCEPT;

#ifdef __cplusplus
}
#endif

#endif  // MAPLIBRE_NATIVE_C_STYLE_H
