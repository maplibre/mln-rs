// Rendering: sessions that draw a map offscreen, into a ring of exported
// textures, or on the caller's thread, and the wakes that drive them.

#include <atomic>
#include <memory>
#include <vector>

#include "testing.hpp"

#ifdef __APPLE__
#include <objc/message.h>
#include <objc/runtime.h>
#endif

using testing::Pixel;

TEST_CASE("a map renders offscreen and reads back") {
  const mln::Runtime runtime;
  const mln::Map map = testing::styled_map(
    runtime, testing::west_blue_style, mln::MapMode::static_
  );
  const mln::PremultipliedRgba8Image image = testing::render_still(map);
  CHECK(image.width == 64);
  CHECK(image.height == 32);
  CHECK(testing::pixel_at(image, 16, 16) == testing::blue);
  CHECK(testing::pixel_at(image, 48, 16) == testing::red);
}

namespace {

/// Demands a frame of `token` and waits until the session reports it.
mln::RenderFrameResult render_frame(
  const mln::RenderSession& session, const testing::Wakes& frames,
  std::uint64_t token
) {
  session.demand_frame({.flags = mln::FrameDemandFlags::force, .token = token});
  std::vector<mln::RenderFrameResult> results = session.drain_frame_results();
  while (results.empty()) {
    frames.wait();
    results = session.drain_frame_results();
  }
  REQUIRE(results.size() == 1);
  CHECK(results[0].token == token);
  CHECK(results[0].disposition == mln::RenderResult::rendered);
  return results[0];
}

}  // namespace

TEST_CASE("an offscreen session renders a frame that reads back") {
  const mln::Runtime runtime;
  const mln::Map map = testing::styled_map(runtime, testing::red_style);
  const testing::Wakes frames;
  testing::Awaited<void> attached;
  const mln::RenderSession session = map.attach(
    testing::offscreen(), nullptr,
    {.driver = mln::RenderDriverKind::core_worker, .frame_wake = frames.wake()},
    attached.completion()
  );
  attached.wait().value();

  render_frame(session, frames, 7);
  const mln::PremultipliedRgba8Image image = testing::read_texture(session);
  CHECK(image.width == 64);
  CHECK(testing::pixel_at(image, 0, 0) == testing::red);
  // An offscreen session keeps its frames.
  try {
    static_cast<void>(session.acquire_frame());
    FAIL("an offscreen session lent a frame");
  } catch (const mln::Error& error) {
    CHECK(error.errc() == mln::Errc::unsupported);
  }

  // The session, map and runtime tear down in order.
  testing::Awaited<void> released;
  session.release(released.completion());
  released.wait().value();
  testing::Awaited<void> map_released;
  map.release(map_released.completion());
  map_released.wait().value();
  testing::Awaited<void> runtime_released;
  runtime.release(runtime_released.completion());
  runtime_released.wait().value();
}

namespace {

/// Renders a frame of `token` and acquires it.
mln::AcquiredFrame render_and_acquire(
  const mln::RenderSession& session, const testing::Wakes& frames,
  std::uint64_t token
) {
  render_frame(session, frames, token);
  std::optional<mln::AcquiredFrame> frame = session.acquire_frame();
  REQUIRE(frame.has_value());
  return std::move(frame).value();
}

}  // namespace

TEST_CASE("an exported ring lends its frames until a release or discard") {
  const mln::Runtime runtime;
  const mln::Map map = testing::styled_map(runtime, testing::red_style);
  const testing::Wakes frames;
  testing::Awaited<void> attached;
  // Without a device, the session renders on the first of the platform's
  // backends whose device exports one of the kinds: IOSurfaces on Apple's
  // platforms, and Vulkan memory elsewhere.
  const mln::RenderSession session = map.attach(
    mln::RenderTarget::ExportedRing{{
      .logical_size = {.width = 64, .height = 32},
      .texture_count = 3,
      .export_kinds =
        mln::GpuExportKind::io_surface | mln::GpuExportKind::opaque_fd,
    }},
    nullptr,
    {.driver = mln::RenderDriverKind::core_worker, .frame_wake = frames.wake()},
    attached.completion()
  );
  const mln::Result<void> result = attached.wait();
  if (const mln::Error* error = result.error()) {
    if (error->errc() == mln::Errc::unsupported) {
      MLN_SKIP("no backend exports the ring's textures");
    }
    result.value();
  }
  const mln::RenderSessionCapabilities capabilities =
    session.get_capabilities();
  const mln::GpuSync finished{.kind = mln::GpuSyncKind::cpu_complete};

  // Without producer sync kinds, a frame finishes before it's acquired.
  mln::AcquiredFrame first = render_and_acquire(session, frames, 1);
  CHECK(first.get_result().token == 1);
  CHECK(first.get_producer_sync().kind == mln::GpuSyncKind::cpu_complete);
  // The texture has the ring's size in pixels.
  std::uint32_t width = 0;
  std::uint32_t height = 0;
  double scale_factor = 0;
  switch (capabilities.export_kind) {
    case mln::GpuExportKind::io_surface: {
      const mln::IoSurfaceFrame surface = first.get_io_surface();
      CHECK(surface.surface != nullptr);
      width = surface.width;
      height = surface.height;
      scale_factor = surface.scale_factor;
      break;
    }
    case mln::GpuExportKind::opaque_fd: {
      const mln::OpaqueFdFrame memory = first.get_opaque_fd();
      CHECK(memory.fd >= 0);
      width = memory.width;
      height = memory.height;
      scale_factor = memory.scale_factor;
      break;
    }
    default:
      FAIL("the ring exports a kind that it wasn't asked for");
  }
  const mln::PhysicalSize size = mln::render_target::compute_physical_size(
    {.width = 64, .height = 32, .scale_factor = scale_factor}
  );
  CHECK(width == size.width);
  CHECK(height == size.height);

  // A view holds the frame, so a release fails and leaves the frame to
  // release again once the view ends.
  {
    const mln::AcquiredFrameView view = first.view_begin();
    try {
      first.release(finished);
      FAIL("the release succeeded while a view held the frame");
    } catch (const mln::Error& error) {
      CHECK(error.errc() == mln::Errc::busy);
    }
    CHECK(first.handle() != mln_acquired_frame{});
  }
  first.release(finished);
  CHECK(first.handle() == mln_acquired_frame{});

  // A discard ends the frame even while a view of it is open.
  mln::AcquiredFrame second = render_and_acquire(session, frames, 2);
  const mln::AcquiredFrameView second_view = second.view_begin();
  second.discard();
  CHECK(second.handle() == mln_acquired_frame{});

  // A frame that the host drops is discarded.
  {
    const mln::AcquiredFrame third = render_and_acquire(session, frames, 3);
  }
  render_and_acquire(session, frames, 4).discard();
}

#ifdef __APPLE__

namespace {

/// Sends `selector`, which takes no arguments, to `receiver`.
// NOLINTNEXTLINE(misc-const-correctness)
void* send(void* receiver, const char* selector) {
  using Send = void* (*)(void*, SEL);
  // NOLINTNEXTLINE(cppcoreguidelines-pro-type-reinterpret-cast)
  return reinterpret_cast<Send>(objc_msgSend)(
    receiver, sel_registerName(selector)
  );
}

/// A new `CAMetalLayer`, which the caller releases.
void* metal_layer() {
  Class layer_class = objc_getClass("CAMetalLayer");
  if (layer_class == nullptr) return nullptr;
  return send(static_cast<void*>(layer_class), "new");
}

}  // namespace

TEST_CASE(
  "a session that this thread drives runs its work when the thread services "
  "it"
) {
  // A Metal layer is the target that a session driven on the caller's
  // thread renders to without the host's device or textures.
  void* const layer = metal_layer();
  if (layer == nullptr) MLN_SKIP("the platform has no CAMetalLayer");
  const std::shared_ptr<void> layer_reference(layer, [](void* object) {
    send(object, "release");
  });
  const mln::Runtime runtime;
  const mln::Map map = testing::styled_map(runtime, testing::red_style);
  const testing::Wakes wakes;

  // The attach completes in a service, on this thread, but nothing promises
  // that, so the flag is atomic.
  const auto attached = std::make_shared<std::atomic<bool>>(false);
  const mln::RenderSession session = map.attach(
    mln::RenderTarget::MetalLayer{
      {.logical_size = {.width = 64, .height = 32}, .layer = layer}
    },
    nullptr,
    {.driver = mln::RenderDriverKind::caller_graphics_thread,
     .frame_wake = wakes.wake(),
     .driver_work_wake = wakes.wake()},
    [attached](const mln::Result<void>& result) {
      CHECK(result.has_value());
      attached->store(true);
    }
  );
  while (!attached->load()) {
    session.service_driver_work();
    if (!attached->load()) wakes.wait();
  }
  CHECK(
    session.get_capabilities().driver ==
    mln::RenderDriverKind::caller_graphics_thread
  );

  session.demand_frame({.flags = mln::FrameDemandFlags::force, .token = 3});
  std::vector<mln::RenderFrameResult> results = session.drain_frame_results();
  while (results.empty()) {
    session.service_driver_work();
    results = session.drain_frame_results();
    if (results.empty()) wakes.wait();
  }
  CHECK(results[0].token == 3);
  CHECK(results[0].disposition == mln::RenderResult::rendered);

  // The release detaches the session in the next service, which still takes
  // the released session, and the handle goes once it completes.
  const auto released = std::make_shared<std::atomic<bool>>(false);
  session.release([released](const mln::Result<void>& result) {
    CHECK(result.has_value());
    released->store(true);
  });
  while (!released->load()) {
    session.service_driver_work();
    if (!released->load()) wakes.wait();
  }
  try {
    session.service_driver_work();
    FAIL("a released session serviced its work");
  } catch (const mln::Error& error) {
    CHECK(error.errc() == mln::Errc::invalid_state);
  }
}

#endif
