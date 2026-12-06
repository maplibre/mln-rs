//! The fixture surface's generated C exports, called as a C host calls them:
//! each test pins a contract of the C lowering (`emit::c_abi`) that a shape
//! of the model has, through the exports that binding-gen writes for it.

#![expect(unsafe_code, reason = "the tests call the C exports")]
#![allow(clippy::unwrap_used, clippy::panic, reason = "tests fail by panicking")]

use core::ffi::c_void;
use core::ptr::{null, null_mut};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use mln_binding_fixture::api::runtime::{MAX_ZOOM_LEVELS, Region, Runtime, RuntimeEvent, ZoomLevels};
use mln_binding_fixture::generated::types::*;
use mln_binding_fixture::testing;
use parking_lot::{Condvar, Mutex};

unsafe extern "C" {
    fn mln_runtime_new(
        options: *const mln_runtime_options,
        out: *mut mln_runtime,
        d: *mut mln_diagnostic,
    ) -> mln_status;
    fn mln_runtime_dispose(runtime: mln_runtime, d: *mut mln_diagnostic) -> mln_status;
    fn mln_runtime_release(
        runtime: mln_runtime,
        completion: *const mln_completion,
        d: *mut mln_diagnostic,
    ) -> mln_status;
    fn mln_runtime_get_info(runtime: mln_runtime, out: *mut mln_runtime_info, d: *mut mln_diagnostic) -> mln_status;
    fn mln_runtime_restore(
        runtime: mln_runtime,
        snapshot: *const u8,
        size: usize,
        d: *mut mln_diagnostic,
    ) -> mln_status;
    fn mln_runtime_merge_into(runtime: mln_runtime, other: mln_runtime, d: *mut mln_diagnostic) -> mln_status;
    fn mln_runtime_request(runtime: mln_runtime, url: mln_buffer_view, d: *mut mln_diagnostic) -> mln_status;
    fn mln_runtime_set_request_callback(
        runtime: mln_runtime,
        questioner: *const mln_request_questioner,
        d: *mut mln_diagnostic,
    ) -> mln_status;
    fn mln_runtime_set_header_source(
        runtime: mln_runtime,
        source: *const mln_header_sourcing,
        d: *mut mln_diagnostic,
    ) -> mln_status;
    fn mln_header_source_response_push(
        response: *mut mln_header_source_response,
        item: *const mln_request_header,
        d: *mut mln_diagnostic,
    ) -> mln_status;
    fn mln_runtime_set_url_rewriter(
        runtime: mln_runtime,
        rewriting: *const mln_url_rewriting,
        d: *mut mln_diagnostic,
    ) -> mln_status;
    fn mln_url_rewriter_response_set(
        response: *mut mln_url_rewriter_response,
        value: mln_buffer_view,
        d: *mut mln_diagnostic,
    ) -> mln_status;
    fn mln_request_question_block(question: mln_request_question, d: *mut mln_diagnostic) -> mln_status;
    fn mln_request_question_release(question: mln_request_question);
    fn mln_runtime_get_zoom_levels(
        runtime: mln_runtime,
        out: *mut mln_zoom_levels,
        d: *mut mln_diagnostic,
    ) -> mln_status;
    fn mln_runtime_list_regions(
        runtime: mln_runtime,
        completion: *const mln_completion,
        d: *mut mln_diagnostic,
    ) -> mln_status;
    fn mln_runtime_regions(runtime: mln_runtime, out: *mut mln_region_list, d: *mut mln_diagnostic) -> mln_status;
    fn mln_runtime_measure_regions(
        runtime: mln_runtime,
        ids: *const i64,
        id_count: usize,
        out_sizes: *mut u64,
        d: *mut mln_diagnostic,
    ) -> mln_status;
    fn mln_runtime_prefetch(
        runtime: mln_runtime,
        options: *const mln_prefetch_options,
        d: *mut mln_diagnostic,
    ) -> mln_status;
    fn mln_runtime_watch(runtime: mln_runtime, options: *const mln_watch_options, d: *mut mln_diagnostic)
    -> mln_status;
    fn mln_registry_load(
        path: mln_buffer_view,
        out: *mut mln_registry,
        completion: *const mln_completion,
        d: *mut mln_diagnostic,
    ) -> mln_status;
    fn mln_registry_release(registry: mln_registry);
    fn mln_map_new(surface: *const mln_surface, out: *mut mln_map, d: *mut mln_diagnostic) -> mln_status;
    fn mln_map_get_zoom(map: mln_map, out: *mut f64, out_has: *mut bool, d: *mut mln_diagnostic) -> mln_status;
    fn mln_map_set_center(
        map: mln_map,
        center: *const mln_lat_lng,
        zoom: *const f64,
        overlays: *const mln_debug_overlay_flags,
        d: *mut mln_diagnostic,
    ) -> mln_status;
    fn mln_map_get_center(map: mln_map, out: *mut mln_lat_lng, d: *mut mln_diagnostic) -> mln_status;
    fn mln_map_follow(map: mln_map, leader: mln_map, d: *mut mln_diagnostic) -> mln_status;
    fn mln_map_set_window(map: mln_map, window: *const mln_native_window, d: *mut mln_diagnostic) -> mln_status;
    fn mln_map_get_window(map: mln_map, out: *mut mln_native_window, d: *mut mln_diagnostic) -> mln_status;
    fn mln_map_get_leader(map: mln_map, out: *mut mln_map, d: *mut mln_diagnostic) -> mln_status;
    fn mln_map_acquire_frame(
        map: mln_map,
        images: *const mln_frame_images,
        out: *mut mln_frame,
        d: *mut mln_diagnostic,
    ) -> mln_status;
    fn mln_frame_get_images(frame: mln_frame, out: *mut mln_frame_images, d: *mut mln_diagnostic) -> mln_status;
    fn mln_frame_present(frame: mln_frame, times: u32, d: *mut mln_diagnostic) -> mln_status;
    fn mln_frame_discard(frame: mln_frame, d: *mut mln_diagnostic) -> mln_status;
    fn mln_map_release(map: mln_map);
    fn mln_map_get_surface(map: mln_map, out: *mut mln_surface, d: *mut mln_diagnostic) -> mln_status;
    fn mln_map_get_camera(map: mln_map, out: *mut mln_camera_options, d: *mut mln_diagnostic) -> mln_status;
    fn mln_map_get_status(map: mln_map, out: *mut mln_map_status, d: *mut mln_diagnostic) -> mln_status;
    fn mln_map_jump_to(map: mln_map, options: *const mln_camera_options, d: *mut mln_diagnostic) -> mln_status;
    fn mln_map_read_camera(map: mln_map, completion: *const mln_completion, d: *mut mln_diagnostic) -> mln_status;
    fn mln_map_pad(map: mln_map, options: *const mln_padding_options, d: *mut mln_diagnostic) -> mln_status;
    fn mln_delivery_queue_create(
        options: *const mln_delivery_queue_options,
        out: *mut mln_delivery_queue,
        d: *mut mln_diagnostic,
    ) -> mln_status;
    fn mln_runtime_set_event_handler(
        runtime: mln_runtime,
        handler: *const mln_runtime_event_handler,
        completion: *const mln_completion,
        d: *mut mln_diagnostic,
    ) -> mln_status;
    fn mln_delivery_queue_dispatch(queue: mln_delivery_queue, d: *mut mln_diagnostic) -> mln_status;
    fn mln_delivery_queue_release(queue: mln_delivery_queue);
    fn mln_runtime_download_zoom_levels(
        runtime: mln_runtime,
        levels: mln_zoom_levels,
        d: *mut mln_diagnostic,
    ) -> mln_status;
    fn mln_host_work_new(services: u32, out_work: *mut mln_host_work, d: *mut mln_diagnostic) -> mln_status;
    fn mln_runtime_create_work(
        runtime: mln_runtime,
        services: u32,
        handler: *const mln_request_handler,
        out_work: *mut mln_host_work,
        d: *mut mln_diagnostic,
    ) -> mln_status;
    fn mln_host_work_dispose(work: mln_host_work, d: *mut mln_diagnostic) -> mln_status;
    fn mln_host_work_release(
        work: mln_host_work,
        completion: *const mln_completion,
        d: *mut mln_diagnostic,
    ) -> mln_status;
    fn mln_host_work_service(work: mln_host_work, out_count: *mut u32, d: *mut mln_diagnostic) -> mln_status;
    fn mln_host_work_get_service_count(work: mln_host_work, out_count: *mut u32, d: *mut mln_diagnostic) -> mln_status;
}

fn view(text: &str) -> mln_buffer_view {
    mln_buffer_view { data: text.as_ptr().cast(), size: text.len() }
}

/// The text that `view` names.
///
/// # Safety
///
/// `view` names UTF-8 that is still alive.
unsafe fn text(view: mln_buffer_view) -> String {
    if view.size == 0 {
        return String::new();
    }
    // SAFETY: the caller's contract.
    let bytes = unsafe { core::slice::from_raw_parts(view.data.cast::<u8>(), view.size) };
    String::from_utf8(bytes.to_vec()).unwrap()
}

fn runtime() -> (mln_runtime, Runtime) {
    let mut handle = 0;
    let path = "cache.db";
    let options = mln_runtime_options {
        size: size_of::<mln_runtime_options>() as u32,
        fields: 0,
        cache_path: view(path),
        registry: 0,
        maximum_cache_size: 0,
        tags: null(),
        tag_count: 0,
        statuses: null(),
        status_count: 0,
        stretch_x: null(),
        stretch_x_count: 0,
    };
    // SAFETY: valid arguments.
    assert_eq!(unsafe { mln_runtime_new(&raw const options, &raw mut handle, null_mut()) }, MLN_STATUS_OK);
    (handle, testing::runtime(handle).unwrap())
}

fn info_struct() -> mln_runtime_info {
    mln_runtime_info {
        size: size_of::<mln_runtime_info>() as u32,
        map_count: 0,
        cache_path: mln_buffer_view { data: null(), size: 0 },
        snapshot: null(),
        snapshot_size: 0,
    }
}

/// A runtime's info as C reads it, and the memory that it lends.
///
/// # Safety
///
/// `info` lends memory that is still valid.
unsafe fn read_info(info: &mln_runtime_info) -> (String, Vec<u8>) {
    // SAFETY: the caller's contract.
    let path = unsafe { text(info.cache_path) };
    let snapshot = if info.snapshot_size == 0 {
        Vec::new()
    } else {
        // SAFETY: the caller's contract.
        unsafe { core::slice::from_raw_parts(info.snapshot, info.snapshot_size) }.to_vec()
    };
    (path, snapshot)
}

fn queue() -> mln_delivery_queue {
    let mut queue = 0;
    // SAFETY: valid arguments.
    assert_eq!(unsafe { mln_delivery_queue_create(null(), &raw mut queue, null_mut()) }, MLN_STATUS_OK);
    queue
}

/// A completion that keeps each result's status and the items of its value,
/// which `read` copies while the callback runs. A completion without a queue
/// runs on a library thread, so [`wait`](Self::wait) waits for its results.
struct Results<T> {
    results: Mutex<Vec<(mln_status, Vec<T>)>>,
    arrived: Condvar,
    read: fn(*const c_void) -> T,
}

impl<T> Results<T> {
    fn new(read: fn(*const c_void) -> T) -> Arc<Self> {
        Arc::new(Self { results: Mutex::new(Vec::new()), arrived: Condvar::new(), read })
    }

    fn completion(self: &Arc<Self>) -> mln_completion {
        unsafe extern "C" fn callback<T>(user_data: *mut c_void, result: *const mln_completion_result) {
            // SAFETY: the user data is the `Results` that `completion` lent, and the result is valid until the
            // callback returns.
            let (results, result) = unsafe { (&*user_data.cast::<Results<T>>(), &*result) };
            let items = (0..result.value_count)
                .map(|index| {
                    // SAFETY: the items are `value_size` bytes apart.
                    let item = unsafe { result.value.cast::<u8>().add(index * result.value_size as usize) };
                    (results.read)(item.cast())
                })
                .collect();
            results.results.lock().push((result.status, items));
            results.arrived.notify_all();
        }
        unsafe extern "C" fn release<T>(user_data: *mut c_void) {
            // SAFETY: the reference that `completion` gave.
            drop(unsafe { Arc::from_raw(user_data.cast::<Results<T>>()) });
        }
        mln_completion {
            size: size_of::<mln_completion>() as u32,
            callback: Some(callback::<T>),
            user_data: Arc::into_raw(Arc::clone(self)).cast_mut().cast(),
            release_user_data: Some(release::<T>),
            queue: 0,
        }
    }

    /// The results that have arrived so far.
    fn take(&self) -> Vec<(mln_status, Vec<T>)> {
        core::mem::take(&mut self.results.lock())
    }

    /// Waits until `count` results have arrived, and takes them.
    fn wait(&self, count: usize) -> Vec<(mln_status, Vec<T>)> {
        let mut results = self.results.lock();
        while results.len() < count {
            self.arrived.wait(&mut results);
        }
        core::mem::take(&mut *results)
    }
}

#[test]
fn a_lent_result_stays_valid_until_the_next_call_from_any_thread() {
    let (handle, runtime) = runtime();
    runtime.restore(b"first").unwrap();
    // A call on another thread, as a host's task that moves between threads
    // makes, lends a result that outlives that thread.
    let mut first = info_struct();
    // The address, as the struct's pointers aren't `Send`.
    let out = (&raw mut first).expose_provenance();
    std::thread::scope(|scope| {
        scope.spawn(|| {
            let out = core::ptr::with_exposed_provenance_mut::<mln_runtime_info>(out);
            // SAFETY: valid arguments, and the struct outlives the thread.
            assert_eq!(unsafe { mln_runtime_get_info(handle, out, null_mut()) }, MLN_STATUS_OK);
        });
    });
    // SAFETY: no call of the function came since.
    assert_eq!(unsafe { read_info(&first) }, ("cache.db".to_owned(), b"first".to_vec()));
    runtime.restore(b"second").unwrap();
    let mut again = info_struct();
    // SAFETY: valid arguments.
    assert_eq!(unsafe { mln_runtime_get_info(handle, &raw mut again, null_mut()) }, MLN_STATUS_OK);
    // SAFETY: the newest result is valid.
    assert_eq!(unsafe { read_info(&again) }, ("cache.db".to_owned(), b"second".to_vec()));
    // SAFETY: valid arguments.
    assert_eq!(unsafe { mln_runtime_dispose(handle, null_mut()) }, MLN_STATUS_OK);
}

#[test]
fn a_call_that_consumes_handles_retires_each_of_them_whatever_it_returns() {
    let (stale, _) = runtime();
    let (other, other_runtime) = runtime();
    // SAFETY: valid arguments.
    assert_eq!(unsafe { mln_runtime_dispose(stale, null_mut()) }, MLN_STATUS_OK);
    // SAFETY: valid arguments.
    assert_eq!(unsafe { mln_runtime_merge_into(stale, other, null_mut()) }, MLN_STATUS_INVALID_STATE);
    let mut info = info_struct();
    // SAFETY: valid arguments.
    assert_eq!(unsafe { mln_runtime_get_info(other, &raw mut info, null_mut()) }, MLN_STATUS_INVALID_STATE);
    // The surface never ran, so `other` is the host's no longer, but alive.
    assert!(!other_runtime.is_released());
}

#[test]
fn dispose_after_release_or_dispose_succeeds_and_a_second_release_fails() {
    let (released, runtime) = runtime();
    // SAFETY: valid arguments.
    assert_eq!(unsafe { mln_runtime_release(released, null(), null_mut()) }, MLN_STATUS_INVALID_ARGUMENT);
    let results = Results::new(|_| ());
    let completion = results.completion();
    // SAFETY: valid arguments.
    assert_eq!(unsafe { mln_runtime_release(released, &raw const completion, null_mut()) }, MLN_STATUS_OK);
    assert_eq!(results.wait(1), [(MLN_STATUS_OK, vec![])]);
    assert!(runtime.is_released());
    for _ in 0..2 {
        // SAFETY: valid arguments.
        assert_eq!(unsafe { mln_runtime_dispose(released, null_mut()) }, MLN_STATUS_OK);
    }
    let completion = results.completion();
    // SAFETY: valid arguments.
    assert_eq!(unsafe { mln_runtime_release(released, &raw const completion, null_mut()) }, MLN_STATUS_INVALID_STATE);
}

/// A request callback's host: the questions it got, and whether it blocks
/// them before it releases them.
struct Asker {
    asked: Mutex<Vec<(String, mln_runtime)>>,
    block: bool,
    released: AtomicUsize,
}

unsafe extern "C" fn ask(
    user_data: *mut c_void,
    info: *const mln_request_info,
    question: mln_request_question,
    source: u64,
) {
    // SAFETY: the `Asker` that the test registered, and a URL valid until the callback returns.
    let (asker, url) = unsafe { (&*user_data.cast::<Asker>(), text((*info).url)) };
    asker.asked.lock().push((url, source));
    if asker.block {
        // SAFETY: the host's question.
        assert_eq!(unsafe { mln_request_question_block(question, null_mut()) }, MLN_STATUS_OK);
    }
    // SAFETY: the question is the host's, which it releases.
    unsafe { mln_request_question_release(question) };
}

unsafe extern "C" fn release_asker(user_data: *mut c_void) {
    // SAFETY: the `Asker` that the test registered.
    unsafe { &*user_data.cast::<Asker>() }.released.fetch_add(1, Ordering::SeqCst);
}

fn set_asker(handle: mln_runtime, asker: &Asker, queue: mln_delivery_queue) {
    let questioner = mln_request_questioner {
        size: size_of::<mln_request_questioner>() as u32,
        callback: Some(ask),
        user_data: core::ptr::from_ref(asker).cast_mut().cast(),
        release_user_data: Some(release_asker),
        queue,
    };
    // SAFETY: valid arguments.
    assert_eq!(unsafe { mln_runtime_set_request_callback(handle, &raw const questioner, null_mut()) }, MLN_STATUS_OK);
}

#[test]
fn an_object_that_a_callback_gives_is_the_hosts_and_an_undelivered_one_drops() {
    for (block, dispatch) in [(false, true), (true, true), (false, false)] {
        let (handle, runtime) = runtime();
        let asker = Asker { asked: Mutex::new(Vec::new()), block, released: AtomicUsize::new(0) };
        let queue = queue();
        set_asker(handle, &asker, queue);
        // SAFETY: valid arguments.
        assert_eq!(unsafe { mln_runtime_request(handle, view("https://a.test/tile"), null_mut()) }, MLN_STATUS_OK);
        // The call waits in the queue, with the question.
        assert_eq!(runtime.answers(), []);
        if dispatch {
            // SAFETY: valid arguments.
            assert_eq!(unsafe { mln_delivery_queue_dispatch(queue, null_mut()) }, MLN_STATUS_OK);
            assert_eq!(*asker.asked.lock(), [("https://a.test/tile".to_owned(), handle)]);
        }
        // SAFETY: the test's queue; a call still in it is dropped without running.
        unsafe { mln_delivery_queue_release(queue) };
        assert_eq!(
            runtime.answers(),
            [("https://a.test/tile".to_owned(), block)],
            "block {block}, dispatch {dispatch}"
        );
        // SAFETY: valid arguments.
        assert_eq!(unsafe { mln_runtime_dispose(handle, null_mut()) }, MLN_STATUS_OK);
    }
}

#[test]
fn a_callbacks_list_of_records_lives_until_its_queued_call_returns() {
    unsafe extern "C" fn events(user_data: *mut c_void, events: *const mln_runtime_event_list) {
        // SAFETY: the test's batches, and a list view valid until the callback returns.
        let (batches, events) = unsafe { (&*user_data.cast::<Mutex<Vec<Vec<(i64, String)>>>>(), &*events) };
        assert_eq!(events.size as usize, size_of::<mln_runtime_event_list>());
        let batch = (0..events.count)
            .map(|index| {
                // SAFETY: `count` items, `item_size` bytes apart, and their messages, valid until the callback
                // returns.
                unsafe {
                    let event = &*events.items.byte_add(index * events.item_size as usize);
                    (event.region, text(event.message))
                }
            })
            .collect();
        batches.lock().push(batch);
    }

    let (handle, runtime) = runtime();
    let batches: Mutex<Vec<Vec<(i64, String)>>> = Mutex::new(Vec::new());
    let queue = queue();
    let handler = mln_runtime_event_handler {
        size: size_of::<mln_runtime_event_handler>() as u32,
        callback: Some(events),
        user_data: core::ptr::from_ref(&batches).cast_mut().cast(),
        release_user_data: None,
        queue,
    };
    // SAFETY: valid arguments.
    assert_eq!(unsafe { mln_runtime_set_event_handler(handle, &raw const handler, null(), null_mut()) }, MLN_STATUS_OK);
    let event =
        |region, message: &str| RuntimeEvent { region, message: message.to_owned(), levels: ZoomLevels::default() };
    runtime.send_events(&[event(1, "loaded"), event(2, "")]);
    runtime.send_events(&[]);
    // A list longer than C's capacity for it drops the call.
    let too_many = ZoomLevels { levels: vec![0; MAX_ZOOM_LEVELS as usize + 1] };
    runtime.send_events(&[RuntimeEvent { levels: too_many, ..event(3, "dropped") }]);
    // SAFETY: valid arguments; the calls run after the events they copied are gone.
    assert_eq!(unsafe { mln_delivery_queue_dispatch(queue, null_mut()) }, MLN_STATUS_OK);
    assert_eq!(*batches.lock(), [vec![(1, "loaded".to_owned()), (2, String::new())], vec![]]);
    // SAFETY: valid arguments.
    assert_eq!(unsafe { mln_runtime_dispose(handle, null_mut()) }, MLN_STATUS_OK);
    // SAFETY: the test's queue.
    unsafe { mln_delivery_queue_release(queue) };
}

#[test]
fn a_synchronous_callback_answers_with_the_items_it_pushes() {
    unsafe extern "C" fn headers(
        _user_data: *mut c_void,
        url: mln_buffer_view,
        out_response: *mut mln_header_source_response,
    ) -> mln_status {
        // SAFETY: the URL is valid until the callback returns.
        let url = unsafe { text(url) };
        let header = mln_request_header { name: view("X-Url"), value: view(&url) };
        // SAFETY: the response is valid until the callback returns.
        unsafe { mln_header_source_response_push(out_response, &raw const header, null_mut()) }
    }
    let (handle, runtime) = runtime();
    let source = mln_header_sourcing {
        size: size_of::<mln_header_sourcing>() as u32,
        callback: Some(headers),
        user_data: null_mut(),
        release_user_data: None,
        headers: null(),
        header_count: 0,
    };
    // SAFETY: valid arguments.
    assert_eq!(unsafe { mln_runtime_set_header_source(handle, &raw const source, null_mut()) }, MLN_STATUS_OK);
    // SAFETY: valid arguments.
    assert_eq!(unsafe { mln_runtime_request(handle, view("https://b.test"), null_mut()) }, MLN_STATUS_OK);
    let sent: Vec<(String, String)> =
        runtime.sent_headers().into_iter().map(|header| (header.name, header.value)).collect();
    assert_eq!(sent, [("X-Url".to_owned(), "https://b.test".to_owned())]);
    // The rules stand in for a callback.
    let rules = [mln_request_header { name: view("A"), value: view("1") }];
    let source = mln_header_sourcing { callback: None, headers: rules.as_ptr(), header_count: 1, ..source };
    // SAFETY: valid arguments.
    assert_eq!(unsafe { mln_runtime_set_header_source(handle, &raw const source, null_mut()) }, MLN_STATUS_OK);
    // SAFETY: valid arguments.
    assert_eq!(unsafe { mln_runtime_request(handle, view("https://b.test"), null_mut()) }, MLN_STATUS_OK);
    assert_eq!(runtime.sent_headers().len(), 1);
    assert_eq!(runtime.sent_headers()[0].name, "A");
    // SAFETY: valid arguments.
    assert_eq!(unsafe { mln_runtime_dispose(handle, null_mut()) }, MLN_STATUS_OK);
}

#[test]
fn a_list_over_its_capacity_fails_rather_than_shortens() {
    let (handle, runtime) = runtime();
    let mut levels = mln_zoom_levels { levels: [0; 8], level_count: 0 };
    runtime.set_zoom_levels(vec![1, 2, 3]);
    // SAFETY: valid arguments.
    assert_eq!(unsafe { mln_runtime_get_zoom_levels(handle, &raw mut levels, null_mut()) }, MLN_STATUS_OK);
    assert_eq!(&levels.levels[..levels.level_count], [1, 2, 3]);
    runtime.set_zoom_levels((0..9).collect());
    // SAFETY: valid arguments.
    assert_eq!(unsafe { mln_runtime_get_zoom_levels(handle, &raw mut levels, null_mut()) }, MLN_STATUS_NATIVE_ERROR);
    // A caller's count beyond the capacity is refused before the array is read.
    let given = mln_zoom_levels { levels: [4; 8], level_count: 9 };
    // SAFETY: valid arguments.
    assert_eq!(unsafe { mln_runtime_download_zoom_levels(handle, given, null_mut()) }, MLN_STATUS_INVALID_ARGUMENT);
    let given = mln_zoom_levels { level_count: 2, ..given };
    // SAFETY: valid arguments.
    assert_eq!(unsafe { mln_runtime_download_zoom_levels(handle, given, null_mut()) }, MLN_STATUS_OK);
    assert_eq!(runtime.get_zoom_levels().levels, [4, 4]);
    // SAFETY: valid arguments.
    assert_eq!(unsafe { mln_runtime_dispose(handle, null_mut()) }, MLN_STATUS_OK);
}

fn read_region(item: *const c_void) -> (i64, String) {
    // SAFETY: the completion's item, a region, valid until its callback returns.
    let region = unsafe { &*item.cast::<mln_region>() };
    // SAFETY: as above.
    (region.id, unsafe { text(region.name) })
}

#[test]
fn lists_cross_as_strided_views_completions_and_callers_arrays() {
    let (handle, runtime) = runtime();
    runtime.set_regions(vec![Region { id: 1, name: "one".to_owned() }, Region { id: 2, name: "two".to_owned() }]);
    let expected = [(1, "one".to_owned()), (2, "two".to_owned())];
    let results = Results::new(read_region);
    let completion = results.completion();
    // SAFETY: valid arguments.
    assert_eq!(unsafe { mln_runtime_list_regions(handle, &raw const completion, null_mut()) }, MLN_STATUS_OK);
    assert_eq!(results.wait(1), [(MLN_STATUS_OK, expected.to_vec())]);
    let mut list = mln_region_list { size: size_of::<mln_region_list>() as u32, item_size: 0, items: null(), count: 0 };
    // SAFETY: valid arguments.
    assert_eq!(unsafe { mln_runtime_regions(handle, &raw mut list, null_mut()) }, MLN_STATUS_OK);
    let lent: Vec<_> = (0..list.count)
        // SAFETY: the list's items, `item_size` bytes apart, lent until the next call.
        .map(|index| read_region(unsafe { list.items.cast::<u8>().add(index * list.item_size as usize) }.cast()))
        .collect();
    assert_eq!(lent, expected);
    let ids = [3, -4];
    let mut sizes = [0; 2];
    // SAFETY: valid arguments.
    let status = unsafe { mln_runtime_measure_regions(handle, ids.as_ptr(), 2, sizes.as_mut_ptr(), null_mut()) };
    assert_eq!((status, sizes), (MLN_STATUS_OK, [30, 40]));
    // An array of no items may be null, out as well as in.
    // SAFETY: valid arguments.
    let status = unsafe { mln_runtime_measure_regions(handle, null(), 0, null_mut(), null_mut()) };
    assert_eq!(status, MLN_STATUS_OK);
    // SAFETY: valid arguments.
    assert_eq!(unsafe { mln_runtime_dispose(handle, null_mut()) }, MLN_STATUS_OK);
}

#[test]
fn a_started_object_is_the_hosts_before_its_completion_runs() {
    let mut registry = 0;
    let results = Results::new(|_| ());
    let completion = results.completion();
    // SAFETY: valid arguments.
    let status = unsafe { mln_registry_load(view("plugins"), &raw mut registry, &raw const completion, null_mut()) };
    assert_eq!(status, MLN_STATUS_OK);
    assert_ne!(registry, 0);
    assert_eq!(results.wait(1), [(MLN_STATUS_OK, vec![])]);
    // SAFETY: the host's handle.
    unsafe { mln_registry_release(registry) };
}

#[test]
fn a_call_that_fails_to_create_an_object_leaves_its_registrations_user_data_with_the_caller() {
    static RELEASED: AtomicUsize = AtomicUsize::new(0);
    unsafe extern "C" fn allows(_user_data: *mut c_void, _url: mln_buffer_view, out: *mut bool) -> mln_status {
        // SAFETY: the library's out-param.
        unsafe { out.write(true) };
        MLN_STATUS_OK
    }
    unsafe extern "C" fn release(_user_data: *mut c_void) {
        RELEASED.fetch_add(1, Ordering::SeqCst);
    }
    let handler = mln_request_handler {
        size: size_of::<mln_request_handler>() as u32,
        callback: Some(allows),
        user_data: null_mut(),
        release_user_data: Some(release),
        allowed_hosts: null(),
        allowed_host_count: 0,
    };
    let (runtime, _) = runtime();
    let mut work = 0;
    // SAFETY: valid arguments.
    let status = unsafe { mln_runtime_create_work(runtime, u32::MAX, &raw const handler, &raw mut work, null_mut()) };
    assert_eq!(status, MLN_STATUS_INVALID_ARGUMENT);
    assert_eq!(work, 0);
    assert_eq!(RELEASED.load(Ordering::SeqCst), 0);

    // SAFETY: valid arguments.
    let status = unsafe { mln_runtime_create_work(runtime, 0, &raw const handler, &raw mut work, null_mut()) };
    assert_eq!(status, MLN_STATUS_OK);
    assert_eq!(RELEASED.load(Ordering::SeqCst), 0);
    // SAFETY: the host's handle.
    assert_eq!(unsafe { mln_host_work_dispose(work, null_mut()) }, MLN_STATUS_OK);
    // The service that ends the work's teardown lets go of the handler.
    let mut count = 0;
    // SAFETY: valid arguments.
    assert_eq!(unsafe { mln_host_work_service(work, &raw mut count, null_mut()) }, MLN_STATUS_OK);
    assert_eq!(RELEASED.load(Ordering::SeqCst), 1);
    // SAFETY: valid arguments.
    assert_eq!(unsafe { mln_runtime_dispose(runtime, null_mut()) }, MLN_STATUS_OK);
}

#[test]
fn a_wake_runs_once_the_options_that_hold_it_are_accepted() {
    static WAKES: AtomicUsize = AtomicUsize::new(0);
    unsafe extern "C" fn wake(_user_data: *mut c_void) {
        WAKES.fetch_add(1, Ordering::SeqCst);
    }
    let (handle, _) = runtime();
    let options = mln_watch_options {
        size: size_of::<mln_watch_options>() as u32,
        fields: 0,
        wake: mln_wake { callback: Some(wake), user_data: null_mut(), release_user_data: None, queue: 0 },
        interval: 0,
    };
    // SAFETY: valid arguments.
    assert_eq!(unsafe { mln_runtime_watch(handle, &raw const options, null_mut()) }, MLN_STATUS_OK);
    // SAFETY: valid arguments.
    assert_eq!(unsafe { mln_runtime_restore(handle, b"x".as_ptr(), 1, null_mut()) }, MLN_STATUS_OK);
    assert_eq!(WAKES.load(Ordering::SeqCst), 1);
    // SAFETY: valid arguments.
    assert_eq!(unsafe { mln_runtime_dispose(handle, null_mut()) }, MLN_STATUS_OK);
}

#[test]
fn an_options_registration_is_optional_and_the_library_releases_one_it_accepts() {
    struct Picks {
        urls: Mutex<Vec<String>>,
        released: AtomicUsize,
    }
    unsafe extern "C" fn pick(user_data: *mut c_void, url: mln_buffer_view, out: *mut u32) -> mln_status {
        // SAFETY: the test's `Picks`, and a view valid for the call.
        unsafe { (*user_data.cast::<Picks>()).urls.lock().push(text(url)) };
        // SAFETY: the library's out-param.
        unsafe { out.write(1) };
        MLN_STATUS_OK
    }
    unsafe extern "C" fn release(user_data: *mut c_void) {
        // SAFETY: the test's `Picks`.
        unsafe { (*user_data.cast::<Picks>()).released.fetch_add(1, Ordering::SeqCst) };
    }
    let (handle, runtime) = runtime();
    runtime.set_regions(vec![Region { id: 1, name: "one".to_owned() }, Region { id: 2, name: "two".to_owned() }]);
    let picks = Picks { urls: Mutex::new(Vec::new()), released: AtomicUsize::new(0) };
    let picking = |size: usize| mln_priority_picking {
        size: size as u32,
        callback: Some(pick),
        user_data: (&raw const picks).cast_mut().cast(),
        release_user_data: Some(release),
    };
    let prefetch = |picker: *const mln_priority_picking| {
        let options = mln_prefetch_options {
            size: size_of::<mln_prefetch_options>() as u32,
            fields: MLN_PREFETCH_OPTION_LIMIT,
            picker,
            limit: 1,
        };
        // SAFETY: valid arguments.
        unsafe { mln_runtime_prefetch(handle, &raw const options, null_mut()) }
    };
    assert_eq!(prefetch(null()), MLN_STATUS_OK);
    let accepted = picking(size_of::<mln_priority_picking>());
    assert_eq!(prefetch(&raw const accepted), MLN_STATUS_OK);
    assert_eq!(*picks.urls.lock(), ["one"]);
    assert_eq!(picks.released.load(Ordering::SeqCst), 1);
    let refused = picking(1);
    assert_ne!(prefetch(&raw const refused), MLN_STATUS_OK);
    assert_eq!(picks.released.load(Ordering::SeqCst), 1);
    // SAFETY: valid arguments.
    assert_eq!(unsafe { mln_runtime_dispose(handle, null_mut()) }, MLN_STATUS_OK);
}

#[test]
fn optional_values_cross_as_pointers_and_presence() {
    let surface = mln_surface {
        kind: MLN_SURFACE_KIND_ANCHORED,
        data: mln_surface_data { anchored: mln_lat_lng { latitude: 1.0, longitude: 2.0 } },
    };
    let mut map = 0;
    // SAFETY: valid arguments.
    assert_eq!(unsafe { mln_map_new(&raw const surface, &raw mut map, null_mut()) }, MLN_STATUS_OK);
    let (mut zoom, mut has) = (7.0, true);
    // SAFETY: valid arguments.
    assert_eq!(unsafe { mln_map_get_zoom(map, &raw mut zoom, &raw mut has, null_mut()) }, MLN_STATUS_OK);
    // An output without a value holds its type's none.
    assert_eq!((zoom, has), (0.0, false));
    let center = mln_lat_lng { latitude: 10.0, longitude: 20.0 };
    let level = 3.5;
    // SAFETY: valid arguments.
    let status = unsafe { mln_map_set_center(map, &raw const center, &raw const level, null(), null_mut()) };
    assert_eq!(status, MLN_STATUS_OK);
    // SAFETY: valid arguments.
    assert_eq!(unsafe { mln_map_get_zoom(map, &raw mut zoom, &raw mut has, null_mut()) }, MLN_STATUS_OK);
    assert_eq!((zoom, has), (3.5, true));
    let mut read = mln_lat_lng { latitude: 0.0, longitude: 0.0 };
    // SAFETY: valid arguments.
    assert_eq!(unsafe { mln_map_get_center(map, &raw mut read, null_mut()) }, MLN_STATUS_OK);
    assert_eq!((read.latitude, read.longitude), (10.0, 20.0));
    assert!(testing::map(map).is_some());
    // SAFETY: the host's handle.
    unsafe { mln_map_release(map) };
}

#[test]
fn an_object_result_is_a_new_handle_that_the_caller_releases() {
    let surface = mln_surface {
        kind: MLN_SURFACE_KIND_DETACHED,
        data: mln_surface_data { anchored: mln_lat_lng { latitude: 0.0, longitude: 0.0 } },
    };
    let (mut map, mut leader) = (0, 0);
    // SAFETY: valid arguments.
    unsafe {
        assert_eq!(mln_map_new(&raw const surface, &raw mut map, null_mut()), MLN_STATUS_OK);
        assert_eq!(mln_map_new(&raw const surface, &raw mut leader, null_mut()), MLN_STATUS_OK);
        assert_eq!(mln_map_follow(map, leader, null_mut()), MLN_STATUS_OK);
    }
    let mut read = 0;
    // SAFETY: valid arguments.
    assert_eq!(unsafe { mln_map_get_leader(map, &raw mut read, null_mut()) }, MLN_STATUS_OK);
    assert_ne!(read, 0);
    assert!(testing::map(read) == testing::map(leader));
    // SAFETY: the host's handles, each released once.
    unsafe {
        mln_map_release(read);
        mln_map_release(leader);
        mln_map_release(map);
    }
}

#[test]
fn a_platform_objects_none_is_null_or_zero_and_a_required_one_is_never() {
    let map = new_map(None);
    let mut object = 0u8;
    let pointer: *mut c_void = (&raw mut object).cast();
    let window = |window, display, texture, canvas| mln_native_window {
        size: size_of::<mln_native_window>() as u32,
        window,
        display,
        texture,
        canvas,
    };
    let read = || {
        let mut out = window(null_mut(), null_mut(), 0, 0);
        // SAFETY: valid arguments.
        assert_eq!(unsafe { mln_map_get_window(map, &raw mut out, null_mut()) }, MLN_STATUS_OK);
        (out.window, out.display, out.texture, out.canvas)
    };
    for (display, texture, canvas) in [(null_mut(), 0, 0), (pointer, 7, 9)] {
        let given = window(pointer, display, texture, canvas);
        // SAFETY: valid arguments.
        assert_eq!(unsafe { mln_map_set_window(map, &raw const given, null_mut()) }, MLN_STATUS_OK);
        assert_eq!(read(), (pointer, display, texture, canvas));
    }
    let without = window(null_mut(), pointer, 7, 9);
    // SAFETY: valid arguments.
    assert_eq!(unsafe { mln_map_set_window(map, &raw const without, null_mut()) }, MLN_STATUS_INVALID_ARGUMENT);
    // SAFETY: the host's handle.
    unsafe { mln_map_release(map) };
}

#[test]
fn a_platform_objects_newtype_holds_none_as_zero_and_requires_an_object_otherwise() {
    let map = new_map(Some(mln_lat_lng { latitude: 1.0, longitude: 2.0 }));
    let images = |color, depth| mln_frame_images { size: size_of::<mln_frame_images>() as u32, color, depth };
    for (color, depth) in [(3, 0), (3, 4)] {
        let mut frame = 0;
        let given = images(color, depth);
        // SAFETY: valid arguments.
        assert_eq!(unsafe { mln_map_acquire_frame(map, &raw const given, &raw mut frame, null_mut()) }, MLN_STATUS_OK);
        let mut read = images(0, 0);
        // SAFETY: the live frame, and a local out record.
        assert_eq!(unsafe { mln_frame_get_images(frame, &raw mut read, null_mut()) }, MLN_STATUS_OK);
        assert_eq!((read.color, read.depth), (color, depth));
        // SAFETY: the host's frame, which the discard ends.
        assert_eq!(unsafe { mln_frame_discard(frame, null_mut()) }, MLN_STATUS_OK);
    }
    let (mut frame, without) = (0, images(0, 4));
    // SAFETY: zeros are a valid `mln_diagnostic`.
    let mut diagnostic: mln_diagnostic = unsafe { core::mem::zeroed() };
    diagnostic.size = size_of::<mln_diagnostic>() as u32;
    // SAFETY: valid arguments.
    let status = unsafe { mln_map_acquire_frame(map, &raw const without, &raw mut frame, &raw mut diagnostic) };
    assert_eq!((status, frame), (MLN_STATUS_INVALID_ARGUMENT, 0));
    // SAFETY: the export wrote a NUL-terminated message.
    let message = unsafe { core::ffi::CStr::from_ptr(diagnostic.message.as_ptr()) }.to_string_lossy();
    assert!(message.contains("mln_frame_images.color"), "{message}");
    // SAFETY: the host's handle.
    unsafe { mln_map_release(map) };
}

#[test]
fn a_method_that_retires_its_object_retires_the_handle_only_once_it_succeeds() {
    let map = new_map(Some(mln_lat_lng { latitude: 1.0, longitude: 2.0 }));
    let images = mln_frame_images { size: size_of::<mln_frame_images>() as u32, color: 3, depth: 0 };
    let acquire = || {
        let mut frame = 0;
        // SAFETY: valid arguments.
        assert_eq!(unsafe { mln_map_acquire_frame(map, &raw const images, &raw mut frame, null_mut()) }, MLN_STATUS_OK);
        frame
    };
    let frame = acquire();
    // A failure leaves the handle to call again.
    // SAFETY: the live frame.
    assert_eq!(unsafe { mln_frame_present(frame, 0, null_mut()) }, MLN_STATUS_INVALID_ARGUMENT);
    // SAFETY: the live frame, which the call ends.
    assert_eq!(unsafe { mln_frame_present(frame, 2, null_mut()) }, MLN_STATUS_OK);
    // SAFETY: a retired handle, which the exports reject.
    assert_eq!(unsafe { mln_frame_discard(frame, null_mut()) }, MLN_STATUS_INVALID_STATE);
    // SAFETY: the live frame, which the call ends.
    assert_eq!(unsafe { mln_frame_discard(acquire(), null_mut()) }, MLN_STATUS_OK);
    let ends = testing::map(map).unwrap().frame_ends();
    assert_eq!(ends, ["presented", "discarded"]);

    // A map without a surface lends no frame: the null handle.
    let detached = new_map(None);
    let mut frame = 0;
    // SAFETY: valid arguments.
    let status = unsafe { mln_map_acquire_frame(detached, &raw const images, &raw mut frame, null_mut()) };
    assert_eq!((status, frame), (MLN_STATUS_OK, 0));
    // SAFETY: the host's handles.
    unsafe {
        mln_map_release(detached);
        mln_map_release(map);
    }
}

fn new_map(anchor: Option<mln_lat_lng>) -> mln_map {
    let surface = mln_surface {
        kind: if anchor.is_some() { MLN_SURFACE_KIND_ANCHORED } else { MLN_SURFACE_KIND_DETACHED },
        data: mln_surface_data { anchored: anchor.unwrap_or(mln_lat_lng { latitude: 0.0, longitude: 0.0 }) },
    };
    let mut map = 0;
    // SAFETY: valid arguments.
    assert_eq!(unsafe { mln_map_new(&raw const surface, &raw mut map, null_mut()) }, MLN_STATUS_OK);
    map
}

#[test]
fn returned_unions_and_options_carry_their_kind_and_the_bits_of_their_values() {
    let map = new_map(Some(mln_lat_lng { latitude: 1.0, longitude: 2.0 }));
    // SAFETY: zero is a valid value of the header structs.
    let (mut surface, mut camera): (mln_surface, mln_camera_options) = unsafe { core::mem::zeroed() };
    camera.size = size_of::<mln_camera_options>() as u32;
    let options = mln_camera_options {
        size: size_of::<mln_camera_options>() as u32,
        fields: MLN_CAMERA_OPTION_CENTER,
        center: mln_lat_lng { latitude: 3.0, longitude: 4.0 },
        padding: mln_edges { fields: MLN_EDGE_TOP, top: 5.0, bottom: 9.0 },
        // SAFETY: zero is a valid value of the header struct, which the unset
        // bit leaves unread.
        surface: unsafe { core::mem::zeroed() },
    };
    // SAFETY: valid arguments.
    unsafe {
        assert_eq!(mln_map_get_surface(map, &raw mut surface, null_mut()), MLN_STATUS_OK);
        assert_eq!(mln_map_jump_to(map, &raw const options, null_mut()), MLN_STATUS_OK);
        assert_eq!(mln_map_get_camera(map, &raw mut camera, null_mut()), MLN_STATUS_OK);
    }
    assert_eq!(surface.kind, MLN_SURFACE_KIND_ANCHORED);
    // SAFETY: the kind names the member.
    let anchor = unsafe { surface.data.anchored };
    assert_eq!((anchor.latitude, anchor.longitude), (1.0, 2.0));
    assert_eq!(camera.fields, MLN_CAMERA_OPTION_CENTER);
    assert_eq!((camera.center.latitude, camera.center.longitude), (3.0, 4.0));
    // The bottom edge's bit was unset, so it reads back as none.
    assert_eq!((camera.padding.fields, camera.padding.top), (MLN_EDGE_TOP, 5.0));
    // SAFETY: the host's handle.
    unsafe { mln_map_release(map) };
}

#[test]
fn an_optional_union_in_options_is_read_only_when_its_bit_is_set() {
    let map = new_map(Some(mln_lat_lng { latitude: 1.0, longitude: 2.0 }));
    let mut options = mln_camera_options {
        size: size_of::<mln_camera_options>() as u32,
        fields: 0,
        center: mln_lat_lng { latitude: 0.0, longitude: 0.0 },
        padding: mln_edges { fields: 0, top: 0.0, bottom: 0.0 },
        // A union of a kind that the library doesn't know, which only its
        // bit makes the export read.
        surface: mln_surface {
            kind: 99,
            data: mln_surface_data { anchored: mln_lat_lng { latitude: 0.0, longitude: 0.0 } },
        },
    };
    // SAFETY: zero is a valid value of the header struct.
    let mut surface: mln_surface = unsafe { core::mem::zeroed() };
    // SAFETY: valid arguments.
    unsafe {
        assert_eq!(mln_map_jump_to(map, &raw const options, null_mut()), MLN_STATUS_OK);
        assert_eq!(mln_map_get_surface(map, &raw mut surface, null_mut()), MLN_STATUS_OK);
    }
    assert_eq!(surface.kind, MLN_SURFACE_KIND_ANCHORED);
    options.fields = MLN_CAMERA_OPTION_SURFACE;
    // SAFETY: valid arguments.
    assert_eq!(unsafe { mln_map_jump_to(map, &raw const options, null_mut()) }, MLN_STATUS_INVALID_ARGUMENT);
    options.surface.kind = MLN_SURFACE_KIND_DETACHED;
    // SAFETY: valid arguments.
    unsafe {
        assert_eq!(mln_map_jump_to(map, &raw const options, null_mut()), MLN_STATUS_OK);
        assert_eq!(mln_map_get_surface(map, &raw mut surface, null_mut()), MLN_STATUS_OK);
    }
    assert_eq!(surface.kind, MLN_SURFACE_KIND_DETACHED);
    // SAFETY: the host's handle.
    unsafe { mln_map_release(map) };
}

#[test]
fn options_that_a_completion_returns_declare_their_own_size() {
    let map = new_map(None);
    let results = Results::new(|item| {
        // SAFETY: the completion's value, valid until its callback returns.
        let camera = unsafe { &*item.cast::<mln_camera_options>() };
        (camera.size, camera.fields)
    });
    let completion = results.completion();
    // SAFETY: valid arguments.
    assert_eq!(unsafe { mln_map_read_camera(map, &raw const completion, null_mut()) }, MLN_STATUS_OK);
    let expected = (size_of::<mln_camera_options>() as u32, MLN_CAMERA_OPTION_CENTER);
    assert_eq!(results.wait(1), [(MLN_STATUS_OK, vec![expected])]);
    // SAFETY: the host's handle.
    unsafe { mln_map_release(map) };
}

#[test]
fn options_and_lists_with_a_bit_are_read_only_when_it_is_set() {
    let map = new_map(None);
    let pad = |options: &mln_padding_options| {
        // SAFETY: valid arguments, which leave unread what their bits don't set.
        unsafe { mln_map_pad(map, options, null_mut()) }
    };
    let zooms = [7.0, 9.0];
    // Without their bits, members that hold garbage are never read.
    // SAFETY: zero is a valid value of the header struct.
    let mut options: mln_padding_options = unsafe { core::mem::zeroed() };
    options.size = size_of::<mln_padding_options>() as u32;
    options.edges.fields = u32::MAX;
    options.zooms = core::ptr::dangling();
    options.zoom_count = usize::MAX;
    assert_eq!(pad(&options), MLN_STATUS_OK);

    options.fields = MLN_PADDING_OPTION_EDGES | MLN_PADDING_OPTION_ZOOMS;
    options.edges = mln_edges { fields: MLN_EDGE_BOTTOM, top: f64::NAN, bottom: 3.0 };
    options.zooms = zooms.as_ptr();
    options.zoom_count = zooms.len();
    assert_eq!(pad(&options), MLN_STATUS_OK);
    // SAFETY: zero is a valid value of the header struct.
    let mut camera: mln_camera_options = unsafe { core::mem::zeroed() };
    camera.size = size_of::<mln_camera_options>() as u32;
    let (mut zoom, mut has_zoom) = (0.0, false);
    // SAFETY: valid arguments.
    unsafe {
        assert_eq!(mln_map_get_camera(map, &raw mut camera, null_mut()), MLN_STATUS_OK);
        assert_eq!(mln_map_get_zoom(map, &raw mut zoom, &raw mut has_zoom, null_mut()), MLN_STATUS_OK);
    }
    assert_eq!((camera.padding.fields, camera.padding.bottom), (MLN_EDGE_BOTTOM, 3.0));
    assert_eq!((has_zoom, zoom), (true, 7.0));

    // Nested options' own bits are checked once their bit is set.
    options.edges.fields = u32::MAX;
    assert_eq!(pad(&options), MLN_STATUS_INVALID_ARGUMENT);
    // SAFETY: the host's handle.
    unsafe { mln_map_release(map) };
}

#[test]
fn an_object_in_a_returned_record_is_lent_until_the_same_thread_calls_again() {
    let (map, leader) = (new_map(None), new_map(None));
    // SAFETY: zero is a valid value of the header struct.
    let mut status: mln_map_status = unsafe { core::mem::zeroed() };
    status.size = size_of::<mln_map_status>() as u32;
    // SAFETY: valid arguments.
    unsafe {
        assert_eq!(mln_map_follow(map, leader, null_mut()), MLN_STATUS_OK);
        assert_eq!(mln_map_get_status(map, &raw mut status, null_mut()), MLN_STATUS_OK);
    }
    // The host's own handle of the object, which it still releases itself.
    assert_eq!((status.surface.kind, status.leader), (MLN_SURFACE_KIND_DETACHED, leader));
    let followed = testing::map(leader).unwrap();
    // SAFETY: the host's handle.
    unsafe { mln_map_release(leader) };
    // SAFETY: valid arguments.
    assert_eq!(unsafe { mln_map_get_status(map, &raw mut status, null_mut()) }, MLN_STATUS_OK);
    let lent = status.leader;
    assert!(lent != 0 && lent != leader);
    assert!(testing::map(lent) == Some(followed));
    // SAFETY: valid arguments.
    assert_eq!(unsafe { mln_map_get_status(map, &raw mut status, null_mut()) }, MLN_STATUS_OK);
    assert!(testing::map(lent).is_none());
    // SAFETY: the host's handle, whose release retires what it lent.
    unsafe { mln_map_release(map) };
    assert!(testing::map(status.leader).is_none());
}

#[test]
fn a_synchronous_callback_answers_with_the_value_it_sets_last() {
    unsafe extern "C" fn rewrite(
        _user_data: *mut c_void,
        url: mln_buffer_view,
        out_response: *mut mln_url_rewriter_response,
    ) -> mln_status {
        // SAFETY: the URL is valid until the callback returns.
        let url = unsafe { text(url) };
        let first = format!("{url}/first");
        let last = format!("{url}/last");
        // SAFETY: the response is valid until the callback returns, and the
        // library copies each value.
        unsafe {
            mln_url_rewriter_response_set(out_response, view(&first), null_mut());
            mln_url_rewriter_response_set(out_response, view(&last), null_mut())
        }
    }
    unsafe extern "C" fn keep(
        _user_data: *mut c_void,
        _url: mln_buffer_view,
        _out_response: *mut mln_url_rewriter_response,
    ) -> mln_status {
        MLN_STATUS_OK
    }
    let (handle, runtime) = runtime();
    let rewriting = mln_url_rewriting {
        size: size_of::<mln_url_rewriting>() as u32,
        callback: Some(rewrite),
        user_data: null_mut(),
        release_user_data: None,
        rules: null(),
        rule_count: 0,
        rule_size: 0,
    };
    // SAFETY: valid arguments.
    unsafe {
        assert_eq!(mln_runtime_set_url_rewriter(handle, &raw const rewriting, null_mut()), MLN_STATUS_OK);
        assert_eq!(mln_runtime_request(handle, view("https://a.test"), null_mut()), MLN_STATUS_OK);
    }
    assert_eq!(runtime.last_url(), "https://a.test/last");
    // A callback that sets nothing answers none, which keeps the URL.
    let rewriting = mln_url_rewriting { callback: Some(keep), ..rewriting };
    // SAFETY: valid arguments.
    unsafe {
        assert_eq!(mln_runtime_set_url_rewriter(handle, &raw const rewriting, null_mut()), MLN_STATUS_OK);
        assert_eq!(mln_runtime_request(handle, view("https://a.test"), null_mut()), MLN_STATUS_OK);
    }
    assert_eq!(runtime.last_url(), "https://a.test");
    // SAFETY: valid arguments.
    assert_eq!(unsafe { mln_runtime_dispose(handle, null_mut()) }, MLN_STATUS_OK);
}

#[test]
fn a_callers_list_of_sized_records_is_read_at_its_stride() {
    // A newer caller's larger rules.
    #[repr(C)]
    struct NewerRule {
        rule: mln_rewrite_rule,
        later: u64,
    }
    let key = [mln_query_parameter { name: view("key"), value: view("k") }];
    let rule = |prefix: &str, parameters: &[mln_query_parameter]| NewerRule {
        rule: mln_rewrite_rule {
            size: size_of::<NewerRule>() as u32,
            prefix: view(prefix),
            parameters: parameters.as_ptr(),
            parameter_count: parameters.len(),
        },
        later: 0,
    };
    let rules = [rule("https://a.test", &[]), rule("https://b.test", &key)];
    let (handle, runtime) = runtime();
    let rewriting = mln_url_rewriting {
        size: size_of::<mln_url_rewriting>() as u32,
        callback: None,
        user_data: null_mut(),
        release_user_data: None,
        rules: rules.as_ptr().cast(),
        rule_count: rules.len(),
        rule_size: size_of::<NewerRule>() as u32,
    };
    // SAFETY: valid arguments.
    unsafe {
        assert_eq!(mln_runtime_set_url_rewriter(handle, &raw const rewriting, null_mut()), MLN_STATUS_OK);
        assert_eq!(mln_runtime_request(handle, view("https://b.test/tile"), null_mut()), MLN_STATUS_OK);
    }
    assert_eq!(runtime.last_url(), "https://b.test/tile?key=k");
    // A stride smaller than a rule declares is the caller's error.
    let narrow = mln_url_rewriting { rule_size: size_of::<mln_rewrite_rule>() as u32, ..rewriting };
    // SAFETY: valid arguments.
    let status = unsafe { mln_runtime_set_url_rewriter(handle, &raw const narrow, null_mut()) };
    assert_eq!(status, MLN_STATUS_INVALID_ARGUMENT);
    // SAFETY: valid arguments.
    assert_eq!(unsafe { mln_runtime_dispose(handle, null_mut()) }, MLN_STATUS_OK);
}

#[test]
fn a_thread_bound_method_refuses_other_threads_and_one_taken_after_release_runs_until_the_release_completes() {
    let mut work: mln_host_work = 0;
    // SAFETY: valid arguments.
    assert_eq!(unsafe { mln_host_work_new(0, &raw mut work, null_mut()) }, MLN_STATUS_OK);
    let service = |function: unsafe extern "C" fn(mln_host_work, *mut u32, *mut mln_diagnostic) -> mln_status| {
        let mut count = 0;
        // SAFETY: valid arguments.
        let status = unsafe { function(work, &raw mut count, null_mut()) };
        (status, count)
    };
    assert_eq!(service(mln_host_work_service), (MLN_STATUS_OK, 1));
    std::thread::scope(|scope| {
        scope.spawn(|| assert_eq!(service(mln_host_work_get_service_count).0, MLN_STATUS_WRONG_THREAD));
    });
    let results = Results::new(|_| ());
    let completion = results.completion();
    // SAFETY: valid arguments.
    assert_eq!(unsafe { mln_host_work_release(work, &raw const completion, null_mut()) }, MLN_STATUS_OK);
    assert_eq!(results.take(), []);
    assert_eq!(service(mln_host_work_get_service_count).0, MLN_STATUS_INVALID_STATE);
    std::thread::scope(|scope| {
        scope.spawn(|| assert_eq!(service(mln_host_work_service).0, MLN_STATUS_WRONG_THREAD));
    });
    assert_eq!(service(mln_host_work_service), (MLN_STATUS_OK, 2));
    assert_eq!(results.take(), [(MLN_STATUS_OK, vec![])]);
    assert_eq!(service(mln_host_work_service).0, MLN_STATUS_INVALID_STATE);
}

#[test]
fn a_dispose_keeps_the_handle_for_the_methods_taken_after_release_until_the_teardown_ends() {
    let mut work: mln_host_work = 0;
    // SAFETY: valid arguments.
    assert_eq!(unsafe { mln_host_work_new(0, &raw mut work, null_mut()) }, MLN_STATUS_OK);
    let service = |function: unsafe extern "C" fn(mln_host_work, *mut u32, *mut mln_diagnostic) -> mln_status| {
        let mut count = 0;
        // SAFETY: valid arguments.
        let status = unsafe { function(work, &raw mut count, null_mut()) };
        (status, count)
    };
    // SAFETY: valid arguments.
    let dispose = || unsafe { mln_host_work_dispose(work, null_mut()) };
    assert_eq!(dispose(), MLN_STATUS_OK);
    assert_eq!(service(mln_host_work_get_service_count).0, MLN_STATUS_INVALID_STATE);
    // A second dispose, or a release, leaves the handle to the teardown that
    // the first started.
    assert_eq!(dispose(), MLN_STATUS_OK);
    let results = Results::new(|_| ());
    let completion = results.completion();
    // SAFETY: valid arguments.
    assert_eq!(unsafe { mln_host_work_release(work, &raw const completion, null_mut()) }, MLN_STATUS_INVALID_STATE);
    // The service that ends the teardown retires the handle.
    assert_eq!(service(mln_host_work_service), (MLN_STATUS_OK, 1));
    assert_eq!(service(mln_host_work_service).0, MLN_STATUS_INVALID_STATE);
    assert_eq!(dispose(), MLN_STATUS_OK);
}
