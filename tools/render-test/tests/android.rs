// The extended Android fleet also draws the suites on GLES and presents
// to a real Android window on the default backend and on Vulkan.
use std::sync::Arc;
use std::time::Duration;

use jni::objects::JValue;
use jni::{jni_sig, jni_str};
use khronos_egl as egl;
use mln_bench_workload::Snapshot;
use mln_bench_workload::paths::{FRAMES, Path, VIEW};
use mln_engine::map::{MapEvent, MapMode};
use mln_engine::target::{BackendType, DemandMode, Device, DeviceOptions, FrameDisposition, Surface};
use mln_engine::{Context, ContextOptions, Map, MapOptions, MapTarget, RenderMode};
use mln_style::time::Instant;
use ndk::native_window::NativeWindow;
use raw_window_handle::{DisplayHandle, HandleError, HasDisplayHandle, HasWindowHandle, WindowHandle};

#[test]
fn render_tests_on_gles() {
    let mut arguments = crate::suite::arguments("render_tests_on_gles");
    // Physical GPUs use the GLES expectations without SwiftShader's exceptions.
    arguments.manifest.set_file_name("linux-opengl.json");
    let factory = render_test::map::factory_with_device(render_test::registry(), || {
        Device::with_backend(BackendType::OpenGL, DeviceOptions::default())
    });
    assert!(crate::suite::run(&arguments, Some(factory)).passed());
}

struct Window(NativeWindow);

impl HasWindowHandle for Window {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        self.0.window_handle()
    }
}

impl HasDisplayHandle for Window {
    fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
        Ok(DisplayHandle::android())
    }
}

/// Give the renderer a real Android buffer queue. The consumer, like a `TextureView`,
/// can latch the latest frame into a GL texture independently of presentation.
#[expect(unsafe_code, reason = "load system EGL and borrow the Java Surface through the NDK")]
fn with_surface(context: &Context, device: Option<Device>, test: impl FnOnce(&mut Map, &mut dyn FnMut() -> i64)) {
    // SAFETY: load Android's system EGL and use its default display.
    let egl = unsafe { egl::DynamicInstance::<egl::EGL1_4>::load_required() }.unwrap();
    let display = unsafe { egl.get_display(egl::DEFAULT_DISPLAY) }.unwrap();
    egl.initialize(display).unwrap();
    let attributes = [egl::SURFACE_TYPE, egl::PBUFFER_BIT, egl::RENDERABLE_TYPE, egl::OPENGL_ES2_BIT, egl::NONE];
    let config = egl.choose_first_config(display, &attributes).unwrap().unwrap();
    let gl = egl.create_context(display, config, None, &[egl::CONTEXT_CLIENT_VERSION, 2, egl::NONE]).unwrap();
    let pbuffer = egl.create_pbuffer_surface(display, config, &[egl::WIDTH, 1, egl::HEIGHT, 1, egl::NONE]).unwrap();
    egl.make_current(display, Some(pbuffer), Some(pbuffer), Some(gl)).unwrap();

    let vm = mln_style::android::java_vm().unwrap();
    vm.attach_current_thread(|env| -> Result<(), jni::errors::Error> {
        // Texture name 1 is unused in this new GLES context.
        let texture =
            env.new_object(jni_str!("android/graphics/SurfaceTexture"), jni_sig!("(I)V"), &[JValue::Int(1)])?;
        env.call_method(
            &texture,
            jni_str!("setDefaultBufferSize"),
            jni_sig!("(II)V"),
            &[JValue::Int(VIEW.width as i32), JValue::Int(VIEW.height as i32)],
        )?;
        let surface = env.new_object(
            jni_str!("android/view/Surface"),
            jni_sig!("(Landroid/graphics/SurfaceTexture;)V"),
            &[JValue::Object(&texture)],
        )?;
        // SAFETY: this thread's JNI environment and the live Surface above.
        let window = unsafe { NativeWindow::from_surface(env.get_raw().cast(), surface.as_raw().cast()) }.unwrap();
        let mut map = context
            .create_map(MapOptions {
                size: VIEW,
                map_mode: MapMode::Continuous,
                system_fonts: false,
                local_ideographs: false,
                ..MapOptions::default()
            })
            .unwrap();
        map.frame_clock().hold(Some(Instant::now()));
        map.set_target(MapTarget::Surface { size: VIEW, surface: Surface::window(Window(window)), device }).unwrap();
        test(&mut map, &mut || {
            // The producer may also have used GLES on this thread.
            egl.make_current(display, Some(pbuffer), Some(pbuffer), Some(gl)).unwrap();
            env.call_method(&texture, jni_str!("updateTexImage"), jni_sig!("()V"), &[]).unwrap();
            env.call_method(&texture, jni_str!("getTimestamp"), jni_sig!("()J"), &[]).unwrap().j().unwrap()
        });
        drop(map);
        env.call_method(&surface, jni_str!("release"), jni_sig!("()V"), &[])?;
        env.call_method(&texture, jni_str!("release"), jni_sig!("()V"), &[])?;
        Ok(())
    })
    .unwrap();
    egl.make_current(display, None, None, None).unwrap();
    egl.destroy_surface(display, pbuffer).unwrap();
    egl.destroy_context(display, gl).unwrap();
    egl.terminate(display).unwrap();
}

fn vulkan() -> Device {
    Device::with_backend(BackendType::Vulkan, DeviceOptions::default()).unwrap()
}

#[test]
fn vulkan_keeps_presenting_after_the_texture_consumer_falls_behind() {
    let context = Context::with_registry(&ContextOptions::default(), render_test::registry()).unwrap();
    with_surface(&context, Some(vulkan()), |map, latch| {
        map.set_style_json(r#"{"version":8,"sources":{},"layers":[{"id":"background","type":"background"}]}"#).unwrap();
        assert_eq!(map.render(DemandMode::Force).unwrap().disposition, FrameDisposition::Rendered);
        let first = latch();
        // Leave a burst of frames queued. Android may drop old frames or
        // throttle the producer, but the original surface must remain usable.
        for _ in 0..12 {
            let frame = map.render(DemandMode::Force).unwrap();
            assert!(matches!(frame.disposition, FrameDisposition::Rendered | FrameDisposition::TargetNotReady));
        }
        let queued = latch();
        assert!(queued > first);
        assert_eq!(map.render(DemandMode::Force).unwrap().disposition, FrameDisposition::Rendered);
        assert!(latch() > queued);
    });
}

#[test]
fn vulkan_presents_liberty_from_cold_start_through_a_pan() {
    present_liberty(Some(vulkan()));
}

#[test]
fn the_default_backend_presents_liberty_from_cold_start_through_a_pan() {
    present_liberty(None);
}

fn present_liberty(device: Option<Device>) {
    let snapshot = Snapshot::find().unwrap();
    let options = ContextOptions { asset_path: Some(snapshot.dir().to_owned()), ..ContextOptions::default() };
    let context = Context::with_registry(&options, render_test::registry()).unwrap();
    let default_backend = device.is_none();
    with_surface(&context, device, |map, latch| {
        if default_backend {
            let output = render_test::test_output_dir(env!("CARGO_TARGET_TMPDIR"));
            std::fs::create_dir_all(&output).unwrap();
            std::fs::write(output.join("default-backend.txt"), format!("{:?}\n", map.device().unwrap().backend()))
                .unwrap();
        }
        let thread = std::thread::current();
        map.set_waker(Some(Arc::new(move || thread.unpark())));
        let camera = Path::Street.camera(&snapshot);
        map.jump_to(&camera(0));
        map.set_style_json(Path::Street.style(&snapshot)).unwrap();
        let mut time = Instant::now();
        let mut draw_loaded = |map: &mut Map| loop {
            time += Duration::from_millis(16);
            map.frame_clock().hold(Some(time));
            let frame = map.render(DemandMode::Force).unwrap();
            assert_eq!(frame.disposition, FrameDisposition::Rendered);
            for event in map.drain_events() {
                match event {
                    MapEvent::RenderError(_)
                    | MapEvent::LoadingFailed(_)
                    | MapEvent::TileAction { error: Some(_), .. }
                    | MapEvent::GlyphsError { .. }
                    | MapEvent::SpriteError(..) => panic!("{event:?}"),
                    _ => {}
                }
            }
            let timestamp = latch();
            if frame.mode == RenderMode::Full {
                break timestamp;
            }
            if !frame.needs_repaint && !map.has_pending_update() {
                std::thread::park();
            }
        };
        let start = draw_loaded(map);
        let mut end = start;
        for i in 1..FRAMES {
            map.jump_to(&camera(i));
            end = draw_loaded(map);
        }
        assert!(end > start);
    });
}
