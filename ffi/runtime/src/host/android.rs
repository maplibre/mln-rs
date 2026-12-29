//! `platform/android.h`: the library's setup in an Android app, and the
//! Android windows that window targets present to.

use core::ffi::c_void;

#[cfg(target_os = "android")]
pub(crate) use window::Window;

use crate::host::error::Error;
use crate::host::types::{mln_diagnostic, mln_status};

/// `mln_android_init()`: what the library needs of the app is the Java VM,
/// whose `HttpURLConnection` fetches HTTP(S) and whose `android.icu` formats
/// numbers and compares strings for the locale-sensitive expressions, the
/// context's assets, which `asset://` URLs load when the runtime has no asset
/// path, and the app's languages, which the system fonts are looked up for.
///
/// # Safety
///
/// Each pointer is null or valid for the header's use of it.
pub unsafe fn mln_android_init(
    jni_env: *mut c_void,
    context: *mut c_void,
    out_diagnostic: *mut mln_diagnostic,
) -> mln_status {
    export!(out_diagnostic, {
        if jni_env.is_null() || context.is_null() {
            return Err(Error::invalid_argument("jni_env and context must not be null"));
        }
        #[cfg(target_os = "android")]
        {
            #[cfg(feature = "system-fonts")]
            // SAFETY: the caller's contract.
            unsafe {
                mln_engine::text::system_fonts::android::init(jni_env);
            }
            // SAFETY: the caller's contract.
            unsafe { mln_engine::storage::android::init(jni_env, context) }.map_err(Error::from)
        }
        #[cfg(not(target_os = "android"))]
        Err(Error::new(mln_style::error::ErrorKind::Unsupported, "Android initialization is not supported"))
    })
}

#[cfg(test)]
#[cfg(not(target_os = "android"))]
mod init_tests {
    use super::*;
    use crate::host::diagnostic::tests::{diagnostic, message};
    use crate::host::types::{MLN_STATUS_INVALID_ARGUMENT, MLN_STATUS_UNSUPPORTED};

    #[test]
    fn android_initialization_needs_its_arguments_and_android() {
        let mut sentinel = 0u8;
        let sentinel: *mut c_void = (&raw mut sentinel).cast();
        for (jni_env, context) in [(core::ptr::null_mut(), sentinel), (sentinel, core::ptr::null_mut())] {
            let mut out = diagnostic();
            // SAFETY: null or local pointers, which the call checks before
            // it would use them, and a local diagnostic.
            assert_eq!(unsafe { mln_android_init(jni_env, context, &raw mut *out) }, MLN_STATUS_INVALID_ARGUMENT);
            assert_eq!(message(&out), "jni_env and context must not be null");
        }
        let mut out = diagnostic();
        // SAFETY: as above; no platform but Android reads them.
        assert_eq!(unsafe { mln_android_init(sentinel, sentinel, &raw mut *out) }, MLN_STATUS_UNSUPPORTED);
        assert_eq!(message(&out), "Android initialization is not supported");
    }
}

#[cfg(target_os = "android")]
mod window {
    use core::ffi::c_void;
    use core::ptr::NonNull;

    use raw_window_handle::{
        AndroidNdkWindowHandle, DisplayHandle, HandleError, HasDisplayHandle, HasWindowHandle, RawWindowHandle,
        WindowHandle,
    };

    #[link(name = "android")]
    unsafe extern "C" {
        fn ANativeWindow_acquire(window: *mut c_void);
        fn ANativeWindow_release(window: *mut c_void);
    }

    /// A reference of the session's own to a host's `ANativeWindow`, which
    /// keeps the window alive until the session lets go of its target.
    pub(crate) struct Window(NonNull<c_void>);

    // SAFETY: an `ANativeWindow`'s references may be taken and released on
    // any thread, and the backends present to it from the session's.
    unsafe impl Send for Window {}
    // SAFETY: as for `Send`; nothing here changes the window.
    unsafe impl Sync for Window {}

    impl Window {
        /// Takes a reference to `window`.
        ///
        /// # Safety
        ///
        /// `window` is a live `ANativeWindow*`.
        pub(crate) unsafe fn acquire(window: NonNull<c_void>) -> Window {
            // SAFETY: the caller's contract.
            unsafe { ANativeWindow_acquire(window.as_ptr()) };
            Window(window)
        }
    }

    impl Drop for Window {
        fn drop(&mut self) {
            // SAFETY: the reference is this one's.
            unsafe { ANativeWindow_release(self.0.as_ptr()) };
        }
    }

    impl HasWindowHandle for Window {
        fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
            let handle = RawWindowHandle::AndroidNdk(AndroidNdkWindowHandle::new(self.0));
            // SAFETY: the reference keeps the window alive.
            Ok(unsafe { WindowHandle::borrow_raw(handle) })
        }
    }

    impl HasDisplayHandle for Window {
        fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
            Ok(DisplayHandle::android())
        }
    }
}

// Windows and hardware buffers made without Java: an `AImageReader`'s
// window, whose images the tests read back, and the hardware buffers of
// exported rings, which they lock.
#[cfg(test)]
#[cfg(all(target_os = "android", any(has_vulkan, has_native_gl)))]
mod tests {
    use core::ffi::{c_int, c_void};

    use parking_lot::{Condvar, Mutex};

    use crate::host::acquired_frame::{acquire, mln_acquired_frame_release, producer_sync, texture_of};
    use crate::host::gpu_device::mln_gpu_device_create;
    use crate::host::map::tests::{create_map, load_style, options, release_map};
    use crate::host::render_session::tests::{attach_options, demand, detach_target, sized, wait_for_result};
    use crate::host::runtime::tests::{create, release};
    #[cfg(has_native_gl)]
    use crate::host::types::MLN_RENDER_BACKEND_OPEN_GL;
    #[cfg(has_vulkan)]
    use crate::host::types::MLN_RENDER_BACKEND_VULKAN;
    use crate::host::types::{
        MLN_ACQUIRED_FRAME_TEXTURE_KIND_ANDROID_HARDWARE_BUFFER, MLN_ACQUIRED_FRAME_TEXTURE_KIND_DMA_BUF,
        MLN_GPU_DEVICE_OPTION_BACKEND, MLN_GPU_EXPORT_KIND_ANDROID_HARDWARE_BUFFER,
        MLN_GPU_EXPORT_KIND_FLAG_ANDROID_HARDWARE_BUFFER, MLN_GPU_SYNC_CPU_COMPLETE,
        MLN_GPU_SYNC_KIND_FLAG_CPU_COMPLETE, MLN_GPU_SYNC_KIND_FLAG_SYNC_FD, MLN_GPU_SYNC_SYNC_FD,
        MLN_RENDER_TARGET_KIND_ANDROID_WINDOW, MLN_RENDER_TARGET_KIND_EXPORTED_RING,
        MLN_RENDER_TARGET_KIND_FLAG_ANDROID_WINDOW, MLN_STATUS_INVALID_STATE, MLN_STATUS_OK, MLN_STATUS_UNSUPPORTED,
        mln_android_window_target, mln_exported_ring_target, mln_gpu_device, mln_gpu_device_options, mln_gpu_sync,
        mln_logical_size, mln_map, mln_render_target, mln_render_target_data,
    };

    #[link(name = "mediandk")]
    unsafe extern "C" {
        fn AImageReader_newWithUsage(
            width: i32,
            height: i32,
            format: i32,
            usage: u64,
            max_images: i32,
            reader: *mut *mut c_void,
        ) -> c_int;
        fn AImageReader_getWindow(reader: *mut c_void, window: *mut *mut c_void) -> c_int;
        fn AImageReader_setImageListener(reader: *mut c_void, listener: *const ImageListener) -> c_int;
        fn AImageReader_acquireLatestImage(reader: *mut c_void, image: *mut *mut c_void) -> c_int;
        fn AImageReader_delete(reader: *mut c_void);
        fn AImage_getWidth(image: *const c_void, width: *mut i32) -> c_int;
        fn AImage_getHeight(image: *const c_void, height: *mut i32) -> c_int;
        fn AImage_getPlaneData(image: *const c_void, plane: i32, data: *mut *mut u8, length: *mut c_int) -> c_int;
        fn AImage_getPlaneRowStride(image: *const c_void, plane: i32, stride: *mut i32) -> c_int;
        fn AImage_delete(image: *mut c_void);
    }

    /// `AHardwareBuffer_Desc`.
    #[repr(C)]
    #[derive(Default)]
    struct Desc {
        width: u32,
        height: u32,
        layers: u32,
        format: u32,
        usage: u64,
        stride: u32,
        rfu0: u32,
        rfu1: u64,
    }

    #[link(name = "nativewindow")]
    unsafe extern "C" {
        #[cfg(feature = "layer-raster")]
        fn AHardwareBuffer_allocate(desc: *const Desc, out_buffer: *mut *mut c_void) -> c_int;
        #[cfg(feature = "layer-raster")]
        fn AHardwareBuffer_release(buffer: *mut c_void);
        fn AHardwareBuffer_describe(buffer: *const c_void, desc: *mut Desc);
        fn AHardwareBuffer_lock(
            buffer: *mut c_void,
            usage: u64,
            fence: c_int,
            rect: *const c_void,
            address: *mut *mut c_void,
        ) -> c_int;
        fn AHardwareBuffer_unlock(buffer: *mut c_void, fence: *mut c_int) -> c_int;
    }

    const EXPECTED_BACKGROUND: [u8; 4] =
        if cfg!(feature = "layer-background") { [255, 0, 0, 255] } else { [0, 0, 0, 0] };
    /// `AIMAGE_FORMAT_RGBA_8888`.
    const RGBA_8888: i32 = 1;
    /// `AHARDWAREBUFFER_USAGE_CPU_READ_OFTEN`.
    const CPU_READ_OFTEN: u64 = 3;
    const NO_DIAGNOSTIC: *mut crate::host::types::mln_diagnostic = core::ptr::null_mut();

    /// `AImageReader_ImageListener`.
    #[repr(C)]
    struct ImageListener {
        context: *mut c_void,
        on_image_available: unsafe extern "C" fn(context: *mut c_void, reader: *mut c_void),
    }

    /// How many images a reader's window presented.
    #[derive(Default)]
    struct Images {
        count: Mutex<u64>,
        arrived: Condvar,
    }

    unsafe extern "C" fn count_image(context: *mut c_void, _reader: *mut c_void) {
        // SAFETY: the reader's `Images`, which outlive its listener.
        let images = unsafe { &*context.cast::<Images>() };
        *images.count.lock() += 1;
        images.arrived.notify_all();
    }

    /// An image reader, whose window a session presents to, and which reads
    /// back what it presented.
    struct Reader {
        reader: *mut c_void,
        /// The images that the reader's listener counts, on the reader's
        /// own thread.
        images: Box<Images>,
    }

    impl Reader {
        fn new(width: i32, height: i32) -> Reader {
            let mut reader = core::ptr::null_mut();
            // SAFETY: a local output.
            let status =
                unsafe { AImageReader_newWithUsage(width, height, RGBA_8888, CPU_READ_OFTEN, 4, &raw mut reader) };
            assert_eq!(status, 0, "an image reader");
            let images = Box::<Images>::default();
            let listener = ImageListener {
                context: core::ptr::from_ref(&*images).cast_mut().cast(),
                on_image_available: count_image,
            };
            // SAFETY: the live reader, and a listener that it copies, whose
            // context the reader outlives.
            assert_eq!(unsafe { AImageReader_setImageListener(reader, &raw const listener) }, 0);
            Reader { reader, images }
        }

        /// The reader's window, which it keeps.
        fn window(&self) -> *mut c_void {
            let mut window = core::ptr::null_mut();
            // SAFETY: the live reader and a local output.
            assert_eq!(unsafe { AImageReader_getWindow(self.reader, &raw mut window) }, 0);
            window
        }

        /// The size and center pixel of the latest image that the window
        /// presented, once it presented one.
        fn center(&self) -> (i32, i32, [u8; 4]) {
            let mut image = core::ptr::null_mut();
            loop {
                let seen = *self.images.count.lock();
                // SAFETY: the live reader and a local output.
                if unsafe { AImageReader_acquireLatestImage(self.reader, &raw mut image) } == 0 {
                    break;
                }
                let mut count = self.images.count.lock();
                while *count == seen {
                    self.images.arrived.wait(&mut count);
                }
            }
            // SAFETY: the reader's image, deleted below, whose one plane has
            // `stride` bytes a row.
            unsafe {
                let (mut width, mut height, mut stride, mut length) = (0, 0, 0, 0);
                let mut data = core::ptr::null_mut();
                AImage_getWidth(image, &raw mut width);
                AImage_getHeight(image, &raw mut height);
                AImage_getPlaneRowStride(image, 0, &raw mut stride);
                assert_eq!(AImage_getPlaneData(image, 0, &raw mut data, &raw mut length), 0);
                let offset = (height / 2 * stride + width / 2 * 4) as usize;
                let mut pixel = [0u8; 4];
                core::ptr::copy_nonoverlapping(data.add(offset), pixel.as_mut_ptr(), 4);
                AImage_delete(image);
                (width, height, pixel)
            }
        }
    }

    impl Drop for Reader {
        fn drop(&mut self) {
            // SAFETY: the reader is this one's, and its listener ends with
            // it, before its `Images` drop.
            unsafe { AImageReader_delete(self.reader) };
        }
    }

    fn window_target(window: *mut c_void, width: u32, height: u32) -> mln_render_target {
        let logical_size = mln_logical_size { width, height };
        let data = mln_render_target_data { android_window: mln_android_window_target { logical_size, window } };
        mln_render_target { kind: MLN_RENDER_TARGET_KIND_ANDROID_WINDOW, data, ..sized() }
    }

    fn red_map(runtime: crate::host::types::mln_runtime) -> mln_map {
        let map = create_map(runtime, &options(1.0));
        let style = r#"{"version":8,"sources":{},"layers":[{"id":"bg","type":"background","paint":{"background-color":"red"}}]}"#;
        load_style(map, style);
        map
    }

    fn attach(map: mln_map, target: &mln_render_target, device: mln_gpu_device, producer: u32) {
        let options =
            crate::host::types::mln_render_attach_options { producer_sync_kinds: producer, ..attach_options() };
        let attached = crate::host::mailbox::client::Client::new();
        // SAFETY: local arguments.
        let status = unsafe { attached.attach(map, target, device, &raw const options) };
        assert_eq!((status, attached.status()), (MLN_STATUS_OK, MLN_STATUS_OK));
    }

    fn capabilities(map: mln_map) -> mln_rpc::api::render::RenderCapabilities {
        crate::host::render_session::capabilities(map).unwrap()
    }

    /// A library device of `backend` that presents to Android windows.
    fn device(backend: u32) -> mln_gpu_device {
        let options = mln_gpu_device_options { fields: MLN_GPU_DEVICE_OPTION_BACKEND, backend, ..sized() };
        let mut device = 0;
        // SAFETY: local arguments.
        assert_eq!(unsafe { mln_gpu_device_create(&raw const options, &raw mut device, NO_DIAGNOSTIC) }, MLN_STATUS_OK);
        let capabilities = crate::host::gpu_device::capabilities(device).unwrap();
        assert_ne!(capabilities.target_kinds & MLN_RENDER_TARGET_KIND_FLAG_ANDROID_WINDOW, 0, "backend {backend}");
        device
    }

    fn rendered(map: mln_map, token: u64) {
        assert_eq!(demand(map, mln_rpc::api::render::DemandMode::Force, token), MLN_STATUS_OK);
        assert_eq!(wait_for_result(map).disposition, mln_rpc::api::render::FrameDisposition::Rendered);
    }

    fn enabled_backends() -> &'static [u32] {
        &[
            #[cfg(has_vulkan)]
            MLN_RENDER_BACKEND_VULKAN,
            #[cfg(has_native_gl)]
            MLN_RENDER_BACKEND_OPEN_GL,
        ]
    }

    // A window target presents to an `ANativeWindow`, moves to another, and
    // outlives the windows that the platform destroys, on each enabled backend
    // device and on the device that the map makes.
    #[test]
    fn an_android_window_target_presents_moves_and_outlives_its_window() {
        let runtime = create();
        let map = red_map(runtime);
        let mut devices: Vec<mln_gpu_device> = enabled_backends().iter().copied().map(device).collect();
        devices.push(0);
        for &device in &devices {
            let first = Reader::new(64, 48);
            attach(map, &window_target(first.window(), 64, 48), device, 0);
            assert!(capabilities(map).presentation);
            rendered(map, 1);
            assert_eq!(first.center(), (64, 48, EXPECTED_BACKGROUND), "device {device}");

            // The map holds its own reference, so the window that it moves to
            // may go away once the call returns.
            let second = Reader::new(80, 40);
            let moved = crate::host::mailbox::client::Client::new();
            // SAFETY: local arguments.
            let status = unsafe { moved.replace(map, &window_target(second.window(), 80, 40)) };
            assert_eq!((status, moved.status()), (MLN_STATUS_OK, MLN_STATUS_OK));
            rendered(map, 2);
            assert_eq!(second.center(), (80, 40, EXPECTED_BACKGROUND), "device {device}");

            // The platform destroys the window: its frames go nowhere, and
            // the map lets go of it.
            drop(second);
            assert_eq!(demand(map, mln_rpc::api::render::DemandMode::Force, 3), MLN_STATUS_OK);
            let disposition = wait_for_result(map).disposition;
            assert!(
                matches!(
                    disposition,
                    mln_rpc::api::render::FrameDisposition::Rendered
                        | mln_rpc::api::render::FrameDisposition::TargetNotReady
                ),
                "device {device}: {disposition:?}"
            );
            let (tx, rx) = std::sync::mpsc::channel();
            let reply = crate::Reply::callback(move |result| {
                let _ = tx.send(result);
            });
            crate::host::map::resolve(map).unwrap().map.release_target(reply).unwrap();
            assert!(rx.recv().unwrap().unwrap().is_none());
            detach_target(map);
        }
        for device in devices {
            crate::host::base::tests::dispose(device);
        }
        release_map(map);
        release(runtime);
    }

    // A window target that replaces a detached target fails without using the
    // window, which a call that fails needn't name.
    #[test]
    fn a_detached_targets_set_target_leaves_the_window_alone() {
        let runtime = create();
        let map = red_map(runtime);
        let reader = Reader::new(64, 48);
        attach(map, &window_target(reader.window(), 64, 48), 0, 0);
        detach_target(map);
        let not_a_window = core::ptr::NonNull::<c_void>::dangling().as_ptr();
        // SAFETY: local arguments; the window is never read.
        let status =
            unsafe { crate::host::mailbox::client::Client::new().replace(map, &window_target(not_a_window, 64, 48)) };
        assert_eq!(status, MLN_STATUS_INVALID_STATE);
        release_map(map);
        release(runtime);
    }

    /// Waits for a frame's producer sync file, if it has one.
    fn wait_for_producer(sync: &mln_rpc::api::render::GpuSync) {
        if sync.kind != MLN_GPU_SYNC_SYNC_FD || (sync.handle as i64) < 0 {
            return;
        }
        let mut waiting = libc::pollfd { fd: sync.handle as i32, events: libc::POLLIN, revents: 0 };
        // SAFETY: a poll of the frame's live sync file.
        assert_eq!(unsafe { libc::poll(&raw mut waiting, 1, 10_000) }, 1, "the frame's sync file signals");
    }

    /// Acquires the map's frame, checks that its hardware buffer is red and of
    /// the host's usage, and returns it and its slot.
    fn read_frame(
        map: mln_map,
        capabilities: &mln_rpc::api::render::RenderCapabilities,
    ) -> (crate::host::types::mln_acquired_frame, u32) {
        let frame = acquire(map).unwrap().unwrap().handle.0;
        let buffer = texture_of(frame, MLN_ACQUIRED_FRAME_TEXTURE_KIND_ANDROID_HARDWARE_BUFFER).unwrap();
        // SAFETY: the variant that the kind names.
        let buffer = unsafe { buffer.android_hardware_buffer };
        let info = crate::host::acquired_frame::frame_info(frame).unwrap();
        assert_eq!((info.width, info.height, info.scale_factor), (64, 48, 1.0));
        assert_eq!(texture_of(frame, MLN_ACQUIRED_FRAME_TEXTURE_KIND_DMA_BUF).err(), Some(MLN_STATUS_UNSUPPORTED));
        let sync = producer_sync(frame).unwrap();
        assert_eq!(sync.kind, capabilities.producer_sync_kind);
        wait_for_producer(&sync);
        let mut desc = Desc::default();
        // SAFETY: the frame's live buffer, locked around the read.
        let center = unsafe {
            AHardwareBuffer_describe(buffer.buffer, &raw mut desc);
            assert_eq!((desc.width, desc.height, desc.layers, desc.format), (64, 48, 1, 1));
            assert_eq!(desc.usage & CPU_READ_OFTEN, CPU_READ_OFTEN);
            let mut data = core::ptr::null_mut();
            assert_eq!(AHardwareBuffer_lock(buffer.buffer, CPU_READ_OFTEN, -1, core::ptr::null(), &raw mut data), 0);
            let offset = (24 * desc.stride as usize + 32) * 4;
            let mut pixel = [0u8; 4];
            core::ptr::copy_nonoverlapping(data.cast::<u8>().add(offset), pixel.as_mut_ptr(), 4);
            assert_eq!(AHardwareBuffer_unlock(buffer.buffer, core::ptr::null_mut()), 0);
            pixel
        };
        assert_eq!(center, EXPECTED_BACKGROUND, "slot {}", info.slot);
        (frame, info.slot)
    }

    // An exported ring of a session that makes its own device, and of one on
    // an OpenGL device, hands out hardware buffers with the host's usage
    // bits, which the CPU reads, and takes back each buffer with the host's
    // sync file before it renders into it again.
    #[test]
    fn an_exported_ring_hands_out_hardware_buffers() {
        #[cfg(has_native_gl)]
        let (gl, devices) = {
            let gl = device(MLN_RENDER_BACKEND_OPEN_GL);
            let capabilities = crate::host::gpu_device::capabilities(gl).unwrap();
            let mut devices = vec![
                #[cfg(has_vulkan)]
                0,
            ];
            if capabilities.export_kinds & MLN_GPU_EXPORT_KIND_FLAG_ANDROID_HARDWARE_BUFFER == 0 {
                eprintln!("skipped: the OpenGL device exports no hardware buffers");
            } else {
                #[cfg(not(has_vulkan))]
                devices.push(0);
                devices.push(gl);
            }
            (gl, devices)
        };
        #[cfg(not(has_native_gl))]
        let devices = [0];
        for device in devices {
            exported_ring_hands_out_hardware_buffers(device);
        }
        #[cfg(has_native_gl)]
        crate::host::base::tests::dispose(gl);
    }

    fn exported_ring_hands_out_hardware_buffers(device: mln_gpu_device) {
        let runtime = create();
        let map = red_map(runtime);
        let ring = mln_exported_ring_target {
            logical_size: mln_logical_size { width: 64, height: 48 },
            texture_count: 3,
            export_kinds: MLN_GPU_EXPORT_KIND_FLAG_ANDROID_HARDWARE_BUFFER,
            dma_buf_formats: core::ptr::null(),
            dma_buf_format_count: 0,
            android_hardware_buffer_usage: CPU_READ_OFTEN,
        };
        let target = mln_render_target {
            kind: MLN_RENDER_TARGET_KIND_EXPORTED_RING,
            data: mln_render_target_data { exported_ring: ring },
            ..sized()
        };
        let producer = MLN_GPU_SYNC_KIND_FLAG_SYNC_FD | MLN_GPU_SYNC_KIND_FLAG_CPU_COMPLETE;
        attach(map, &target, device, producer);
        let capabilities = capabilities(map);
        assert_eq!(capabilities.export_kind, MLN_GPU_EXPORT_KIND_ANDROID_HARDWARE_BUFFER, "device {device}");
        assert!(capabilities.frame_acquisition);
        // A sync file where the device has them.
        assert!(matches!(capabilities.producer_sync_kind, MLN_GPU_SYNC_SYNC_FD | MLN_GPU_SYNC_CPU_COMPLETE));
        // Two rounds of a frame in each buffer, which the host holds until
        // the round ends.
        for round in 0..2 {
            let mut frames = Vec::new();
            for token in 1..=3 {
                rendered(map, 10 * round + token);
                frames.push(read_frame(map, &capabilities));
            }
            let mut slots: Vec<u32> = frames.iter().map(|(_, slot)| *slot).collect();
            slots.sort_unstable();
            assert_eq!(slots, [0, 1, 2], "round {round}");
            for (frame, _) in frames {
                let done = consumer_of(frame, &capabilities);
                // SAFETY: a local sync, whose sync file the call takes.
                assert_eq!(unsafe { mln_acquired_frame_release(frame, &raw const done, NO_DIAGNOSTIC) }, MLN_STATUS_OK);
            }
        }
        release_map(map);
        release(runtime);
    }

    /// What the host's reads of `frame` end with: a sync file where the ring
    /// waits for one, here a duplicate of the frame's own, which has
    /// signaled, and a finished read otherwise.
    fn consumer_of(
        frame: crate::host::types::mln_acquired_frame,
        capabilities: &mln_rpc::api::render::RenderCapabilities,
    ) -> mln_gpu_sync {
        let sync = producer_sync(frame).unwrap();
        let takes_sync_files = capabilities.consumer_sync_kinds & MLN_GPU_SYNC_KIND_FLAG_SYNC_FD != 0;
        if !takes_sync_files || sync.kind != MLN_GPU_SYNC_SYNC_FD || (sync.handle as i64) < 0 {
            return mln_gpu_sync { kind: MLN_GPU_SYNC_CPU_COMPLETE, ..sized() };
        }
        // SAFETY: the frame's live sync file.
        let copy = unsafe { libc::dup(sync.handle as i32) };
        assert!(copy >= 0, "the frame's sync file duplicates");
        mln_gpu_sync { kind: MLN_GPU_SYNC_SYNC_FD, handle: i64::from(copy).cast_unsigned(), ..sized() }
    }

    // An Android AHardwareBuffer published through update_dynamic_images
    // renders into an image source without CPU readback on each enabled backend.
    #[cfg(feature = "layer-raster")]
    #[test]
    fn android_hardware_buffer_dynamic_image_renders_on_vulkan_and_gl() {
        use mln_rpc::api::{DynamicImageRegion, DynamicImageTarget};

        use crate::host::mailbox::client::Client;
        use crate::host::types::{
            MLN_GPU_IMAGE_FRAME_KIND_ANDROID_HARDWARE_BUFFER, MLN_RENDER_TARGET_KIND_OFFSCREEN,
            mln_android_hardware_buffer_image_frame, mln_gpu_image_frame, mln_gpu_image_frame_data,
            mln_offscreen_target,
        };

        const USAGE_CPU_WRITE_OFTEN: u64 = 3 << 4;
        const USAGE_GPU_SAMPLED_IMAGE: u64 = 1 << 8;

        let make_ahb = |rgba: [u8; 4]| -> *mut c_void {
            let desc = Desc {
                width: 4,
                height: 4,
                layers: 1,
                format: RGBA_8888 as u32,
                usage: USAGE_CPU_WRITE_OFTEN | USAGE_GPU_SAMPLED_IMAGE,
                stride: 0,
                rfu0: 0,
                rfu1: 0,
            };
            let mut buf = core::ptr::null_mut();
            // SAFETY: valid descriptor and output pointer.
            assert_eq!(unsafe { AHardwareBuffer_allocate(&raw const desc, &raw mut buf) }, 0);
            assert!(!buf.is_null());
            let mut actual = Desc::default();
            let mut data = core::ptr::null_mut();
            // SAFETY: live hardware buffer locked for CPU write.
            unsafe {
                AHardwareBuffer_describe(buf, &raw mut actual);
                assert_eq!(AHardwareBuffer_lock(buf, USAGE_CPU_WRITE_OFTEN, -1, core::ptr::null(), &raw mut data), 0);
                for y in 0..4usize {
                    let row = data.cast::<u8>().add(y * actual.stride as usize * 4);
                    for x in 0..4usize {
                        core::ptr::copy_nonoverlapping(rgba.as_ptr(), row.add(x * 4), 4);
                    }
                }
                assert_eq!(AHardwareBuffer_unlock(buf, core::ptr::null_mut()), 0);
            }
            buf
        };

        let read_center = |map: mln_map| -> [u8; 4] {
            let image = crate::host::render_session::tests::read_pixels(map).unwrap();
            let offset = ((image.size.height / 2) * image.size.width + image.size.width / 2) as usize * 4;
            image.data[offset..offset + 4].try_into().unwrap()
        };

        let green = make_ahb([0, 255, 0, 255]);
        let blue = make_ahb([0, 0, 255, 255]);

        for &backend in enabled_backends() {
            let dev = device(backend);
            let runtime = create();
            let map = create_map(runtime, &options(1.0));
            let style = r#"{
                "version": 8,
                "sources": {"overlay": {"type": "image", "coordinates": [[-180,85],[180,85],[180,-85],[-180,-85]]}},
                "layers": [{"id": "overlay", "type": "raster", "source": "overlay", "paint": {"raster-fade-duration": 0}}]
            }"#;
            load_style(map, style);

            let target = mln_render_target {
                kind: MLN_RENDER_TARGET_KIND_OFFSCREEN,
                data: mln_render_target_data {
                    offscreen: mln_offscreen_target { logical_size: mln_logical_size { width: 32, height: 32 } },
                },
                ..sized()
            };
            attach(map, &target, dev, 0);

            for (token, (buf, expected)) in [(1, (green, [0, 255, 0, 255])), (2, (blue, [0, 0, 255, 255]))] {
                let frame = mln_gpu_image_frame {
                    size: size_of::<mln_gpu_image_frame>() as u32,
                    kind: MLN_GPU_IMAGE_FRAME_KIND_ANDROID_HARDWARE_BUFFER,
                    data: mln_gpu_image_frame_data {
                        android_hardware_buffer: mln_android_hardware_buffer_image_frame { buffer: buf },
                    },
                    ready_sync: mln_gpu_sync { size: 0, kind: 0, handle: 0, value: 0 },
                };
                let region = DynamicImageRegion {
                    target: DynamicImageTarget::ImageSource("overlay".into()),
                    x: 0,
                    y: 0,
                    width: 4,
                    height: 4,
                };
                Client::new().publish(map, &frame, &[region], MLN_STATUS_OK);
                rendered(map, token);
                assert_eq!(read_center(map), expected, "backend {backend} token {token}");
            }

            detach_target(map);
            release_map(map);
            crate::host::base::tests::dispose(dev);
            release(runtime);
        }

        // SAFETY: release our initial AHardwareBuffer references.
        unsafe {
            AHardwareBuffer_release(green);
            AHardwareBuffer_release(blue);
        }
    }
}
