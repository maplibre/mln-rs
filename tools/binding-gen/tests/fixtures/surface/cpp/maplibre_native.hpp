/// @file
/// MapLibre Native for C++: the binding of mln-rs's C API.
///
/// Generated from mln-rs's binding model by `binding-gen emit cpp`; don't edit
/// it.
///
/// The types and constants are declared in namespace `mln`, and each module's
/// free functions in a namespace of its name, such as `mln::logging`. An
/// object owns its C handle and tears it down when it's destroyed. A function
/// that fails throws `mln::Error`, and a completion receives a `Result`.
/// Callbacks and completions run on the library's threads, or in the dispatch
/// of the `DeliveryQueue` that they name, on a thread of yours.

#ifndef MAPLIBRE_NATIVE_HPP
#define MAPLIBRE_NATIVE_HPP

#include <cstddef>
#include <cstdint>
#include <functional>
#include <optional>
#include <span>
#include <string>
#include <string_view>
#include <utility>
#include <variant>
#include <vector>

#include <maplibre_native_c.h>

#include "maplibre_native/support.hpp"

namespace mln {

/// The most messages that wait for a `LogCallback`.
///
/// C: `MLN_MAX_QUEUED_MESSAGES`
inline constexpr std::uint32_t max_queued_messages = MLN_MAX_QUEUED_MESSAGES;

/// The most zoom levels that `ZoomLevels` holds.
///
/// C: `MLN_MAX_ZOOM_LEVELS`
inline constexpr std::uint32_t max_zoom_levels = MLN_MAX_ZOOM_LEVELS;

/// The severity of a log message.
///
/// A newer library can return values that this binding doesn't name.
///
/// C: `mln_log_severity`
enum class LogSeverity : std::uint32_t {
  info = MLN_LOG_SEVERITY_INFO,
  warning = MLN_LOG_SEVERITY_WARNING,
  error = MLN_LOG_SEVERITY_ERROR,
};

/// A maintenance action on a runtime's cache database.
///
/// A newer library can return values that this binding doesn't name.
///
/// C: `mln_cache_database_operation`
enum class CacheDatabaseOperation : std::uint32_t {
  /// Deletes the ambient cache.
  clear = MLN_CACHE_DATABASE_OPERATION_CLEAR,
  reset = MLN_CACHE_DATABASE_OPERATION_RESET,
};

/// An image of the host's swapchain, by its platform's nonzero integer.
///
/// C: `mln_image_id`
enum class ImageId : std::uint64_t {};

/// A set of `LogSeverity` values.
///
/// C: `mln_log_severity_flags`
class LogSeverities : public FlagSet<LogSeverities, mln_log_severity_flags> {
 public:
  /// The empty set.
  constexpr LogSeverities() noexcept = default;
  /// The set of `value` alone.
  // NOLINTNEXTLINE(*-explicit-constructor)
  constexpr LogSeverities(LogSeverity value) noexcept
      : FlagSet(bit_of(value)) {}

  /// The severities that `logging::set_callback()` logs on a background thread.
  static const LogSeverities default_;

  static const LogSeverities all;

 private:
  static constexpr mln_log_severity_flags bit_of(LogSeverity value) noexcept;
};

constexpr mln_log_severity_flags LogSeverities::bit_of(
  LogSeverity value
) noexcept {
  switch (value) {
    case LogSeverity::info:
      return MLN_LOG_SEVERITY_FLAG_INFO;
    case LogSeverity::warning:
      return MLN_LOG_SEVERITY_FLAG_WARNING;
    case LogSeverity::error:
      return MLN_LOG_SEVERITY_FLAG_ERROR;
  }
  return 0;
}

/// The set of `a` and `b`.
constexpr LogSeverities operator|(LogSeverity a, LogSeverity b) noexcept {
  return LogSeverities(a) | b;
}

inline constexpr LogSeverities LogSeverities::default_ =
  from_bits(MLN_LOG_SEVERITY_FLAG_DEFAULT);

inline constexpr LogSeverities LogSeverities::all =
  from_bits(MLN_LOG_SEVERITY_FLAG_ALL);

/// The overlays that show how the map draws, each a bit of its own.
///
/// C: `mln_debug_overlay_flags`
class DebugOverlays : public FlagSet<DebugOverlays, mln_debug_overlay_flags> {
 public:
  /// The empty set.
  constexpr DebugOverlays() noexcept = default;

  /// The borders of each tile.
  static const DebugOverlays tile_borders;

  /// The boxes that keep labels apart, which `DebugOverlays::tile_borders` and
  /// `DebugOverlays::tile_borders` draw beside.
  static const DebugOverlays collision;

  /// Every overlay.
  static const DebugOverlays all;
};

inline constexpr DebugOverlays DebugOverlays::tile_borders =
  from_bits(MLN_DEBUG_OVERLAY_FLAG_TILE_BORDERS);

inline constexpr DebugOverlays DebugOverlays::collision =
  from_bits(MLN_DEBUG_OVERLAY_FLAG_COLLISION);

inline constexpr DebugOverlays DebugOverlays::all =
  from_bits(MLN_DEBUG_OVERLAY_FLAG_ALL);

struct LogHandler;
struct RuntimeInfo;
struct Region;
struct RegionBatch;
struct ZoomLevels;
class Registry;
class CacheView;
class Runtime;
struct RuntimeOptions;
struct RequestHandler;
struct PriorityPicking;
struct PrefetchOptions;
struct WatchOptions;
struct RequestHeader;
struct HeaderSourcing;
struct QueryParameter;
struct RewriteRule;
struct UrlRewriting;
class RequestQuestion;
struct RequestInfo;
struct RequestQuestioner;
struct RuntimeEvent;
struct RuntimeEventHandler;
class HostWork;
struct LatLng;
struct Edges;
struct CameraOptions;
struct PaddingOptions;
struct SourceState;
class Surface;
struct MapStatus;
struct NativeWindow;
struct FrameImages;
class Frame;
class Map;

/// Receives a log message, of the `max_queued_messages` that wait.
///
/// Threads:
/// Runs on the thread that logged the message.
///
/// `message` is valid only until the callback returns.
///
/// An exception that leaves the callback ends the program.
///
/// C: `mln_log_callback`
using LogCallback = std::function<void(
  LogSeverity severity, std::optional<std::int64_t> code,
  std::string_view message
)>;

/// Decides whether a request may go to the network.
///
/// A request's URL; the result is whether the request may go.
///
/// `url` is valid only until the callback returns.
///
/// The library waits for the callback to return.
///
/// An exception that leaves the callback makes the library go on as if it had
/// no callback.
///
/// C: `mln_request_filter`
using RequestFilter = std::function<bool(std::string_view url)>;

/// Picks a tile's priority, which only a host that can run its code on a
/// library thread gives.
///
/// A tile's URL; the result is its priority.
///
/// `url` is valid only until the callback returns.
///
/// The library waits for the callback to return.
///
/// An exception that leaves the callback makes the library go on as if it had
/// no callback.
///
/// C: `mln_priority_picker`
using PriorityPicker = std::function<std::uint32_t(std::string_view url)>;

/// Adds headers to a request before it goes out.
///
/// A request's URL; the result is the headers to add.
///
/// `url` is valid only until the callback returns.
///
/// The library waits for the callback to return.
///
/// An exception that leaves the callback makes the library go on as if it had
/// no callback.
///
/// The library copies the result before the callback returns.
///
/// C: `mln_header_source`
using HeaderSource =
  std::function<std::vector<RequestHeader>(std::string_view url)>;

/// Rewrites a request's URL before it goes out.
///
/// A request's URL; the result is the URL to load instead, or none to keep it.
///
/// `url` is valid only until the callback returns.
///
/// The library waits for the callback to return.
///
/// An exception that leaves the callback makes the library go on as if it had
/// no callback.
///
/// The library copies the result before the callback returns.
///
/// C: `mln_url_rewriter`
using UrlRewriter =
  std::function<std::optional<std::string>(std::string_view url)>;

/// Asks about each request before it goes out.
///
/// `source` is valid only until the callback returns.
///
/// The callback owns `question`.
///
/// An exception that leaves the callback ends the program.
///
/// C: `mln_request_callback`
using RequestCallback = std::function<void(
  const RequestInfo& info, RequestQuestion question, const Runtime& source
)>;

/// Receives a runtime's events, each batch in the order they happened.
///
/// `events` is valid only until the callback returns.
///
/// An exception that leaves the callback ends the program.
///
/// C: `mln_runtime_event_callback`
using RuntimeEventCallback = std::function<void(Strided<RuntimeEvent> events)>;

/// A log handler, for `logging::set_callback()`.
///
/// C: `mln_log_handler`
struct LogHandler {
  using c_type = mln_log_handler;

  /// The callback that the library calls.
  LogCallback callback;
  /// The queue whose dispatch runs the callback, or null to run it on the
  /// library's threads.
  const DeliveryQueue* queue = nullptr;
  /// The severities that also go to the platform's log; none sends
  /// `LogSeverities::all` nowhere else.
  LogSeverities platform_severities;

  /// The C value of the registration, whose user data, which holds a copy of
  /// the callback, `arena` holds until the call that takes it commits it.
  [[nodiscard]] mln_log_handler to_c(Arena& arena) const;
};

/// What a runtime reports about itself.
///
/// C: `mln_runtime_info`
struct RuntimeInfo {
  using c_type = mln_runtime_info;

  std::uint32_t map_count{};
  std::optional<std::string> cache_path;
  /// The runtime's cache database, as it is on disk.
  std::vector<std::uint8_t> snapshot;

  /// The value of `raw`, the C form of one, with a copy of its text and lists.
  [[nodiscard]] static RuntimeInfo from_c(const mln_runtime_info& raw);

  friend bool operator==(const RuntimeInfo&, const RuntimeInfo&) = default;
};

/// An offline region of a runtime's cache database.
///
/// C: `mln_region`
struct Region {
  using c_type = mln_region;

  std::int64_t id{};
  std::string name;

  /// The value of `raw`, the C form of one, with a copy of its text and lists.
  [[nodiscard]] static Region from_c(const mln_region& raw);

  friend bool operator==(const Region&, const Region&) = default;
};

/// The regions that one download fetched.
///
/// C: `mln_region_batch`
struct RegionBatch {
  using c_type = mln_region_batch;

  std::vector<Region> regions;

  /// The value of `raw`, the C form of one, with a copy of its text and lists.
  [[nodiscard]] static RegionBatch from_c(const mln_region_batch& raw);

  friend bool operator==(const RegionBatch&, const RegionBatch&) = default;
};

/// The zoom levels that a runtime downloads, at most `max_zoom_levels`.
///
/// C: `mln_zoom_levels`
struct ZoomLevels {
  using c_type = mln_zoom_levels;

  FixedList<std::uint16_t, MLN_MAX_ZOOM_LEVELS> levels;

  /// The C value of the record, which points into its text and lists.
  [[nodiscard]] mln_zoom_levels to_c() const;

  /// The value of `raw`, the C form of one, with a copy of its text and lists.
  [[nodiscard]] static ZoomLevels from_c(const mln_zoom_levels& raw);

  friend bool operator==(const ZoomLevels&, const ZoomLevels&) = default;
};

/// A registry of plugins.
///
/// Destroying the object releases it.
///
/// C: `mln_registry`
class Registry {
 public:
  using c_type = mln_registry;

  /// Loads the plugins at `path`, which the registry holds once it's ready.
  ///
  /// Returns the new object at once; `completion` runs once it's ready.
  ///
  /// C: `mln_registry_load`
  [[nodiscard]] static Registry load(
    std::string_view path, Completion<void> completion
  );

  /// Takes over `handle`, which the object then tears down.
  Registry(Adopt /*tag*/, mln_registry handle) noexcept : handle_(handle) {}

  /// The C API's handle, or the null handle once the object is moved or
  /// ended.
  [[nodiscard]] mln_registry handle() const noexcept { return handle_.get(); }

  /// Gives up the C API's handle without tearing it down.
  [[nodiscard]] mln_registry into_handle() && noexcept {
    return handle_.release();
  }

 private:
  static void teardown(mln_registry handle) noexcept;

  using Handle = detail::UniqueHandle<mln_registry, &teardown>;
  Handle handle_;
};

/// A view of a runtime's cache database, which stays open while the view lives.
///
/// Destroying the object releases it.
///
/// C: `mln_cache_view`
class CacheView {
 public:
  using c_type = mln_cache_view;

  /// Takes over `handle`, which the object then tears down.
  CacheView(Adopt /*tag*/, mln_cache_view handle) noexcept : handle_(handle) {}

  /// The C API's handle, or the null handle once the object is moved or
  /// ended.
  [[nodiscard]] mln_cache_view handle() const noexcept { return handle_.get(); }

  /// Gives up the C API's handle without tearing it down.
  [[nodiscard]] mln_cache_view into_handle() && noexcept {
    return handle_.release();
  }

 private:
  static void teardown(mln_cache_view handle) noexcept;

  using Handle = detail::UniqueHandle<mln_cache_view, &teardown>;
  Handle handle_;
};

/// A priority picker, for `PrefetchOptions::picker`.
///
/// C: `mln_priority_picking`
struct PriorityPicking {
  using c_type = mln_priority_picking;

  /// The callback that the library calls.
  PriorityPicker callback;

  /// The C value of the registration, whose user data, which holds a copy of
  /// the callback, `arena` holds until the call that takes it commits it.
  [[nodiscard]] mln_priority_picking to_c(Arena& arena) const;
};

/// How a runtime prefetches tiles.
///
/// C: `mln_prefetch_options`
struct PrefetchOptions {
  using c_type = mln_prefetch_options;

  /// What picks each tile's priority, or none for the order of requests.
  std::optional<PriorityPicking> picker;
  /// The most tiles to prefetch.
  std::optional<std::uint32_t> limit;

  /// The C value of the options, which points into its text and lists, and
  /// into `arena`'s memory.
  [[nodiscard]] mln_prefetch_options to_c(Arena& arena) const;
};

/// The settings of a new runtime.
///
/// C: `mln_runtime_options`
struct RuntimeOptions {
  using c_type = mln_runtime_options;

  /// The cache database's path, or none for no cache.
  std::optional<std::string> cache_path;
  std::optional<Borrowed<Registry>> registry;
  std::optional<std::uint64_t> maximum_cache_size;
  std::vector<std::string> tags;
  std::vector<std::uint32_t> statuses;
  std::vector<float> stretch_x;

  /// The C value of the options, which points into its text and lists, and
  /// into `arena`'s memory.
  [[nodiscard]] mln_runtime_options to_c(Arena& arena) const;

  friend bool operator==(const RuntimeOptions&, const RuntimeOptions&) =
    default;
};

/// How a runtime tells its host that its cache changed.
///
/// C: `mln_watch_options`
struct WatchOptions {
  using c_type = mln_watch_options;

  /// What the runtime calls once the cache changes.
  Wake wake;
  /// The least time between two calls, in milliseconds.
  std::optional<std::uint32_t> interval;

  /// The C value of the options, which points into its text and lists, and
  /// into `arena`'s memory.
  [[nodiscard]] mln_watch_options to_c(Arena& arena) const;
};

/// A runtime, which owns maps and their resources.
///
/// Destroying the object disposes of it, which finishes its teardown in the
/// background: `release()` tears it down in order, and completes once the
/// teardown finishes.
///
/// C: `mln_runtime`
class Runtime {
 public:
  using c_type = mln_runtime;

  /// Creates a runtime.
  ///
  /// C: `mln_runtime_new`
  explicit Runtime(const RuntimeOptions& options = {});

  /// Releases the runtime once its maps are gone.
  ///
  /// Errors:
  /// - `Errc::invalid_state` when the runtime still has maps.
  ///
  /// C: `mln_runtime_release`
  void release(Completion<void> completion) const;

  /// Releases the runtime in the background.
  ///
  /// C: `mln_runtime_dispose`
  void dispose() const;

  /// Runs a `CacheDatabaseOperation` on the runtime's database.
  ///
  /// Completion errors:
  /// - `Errc::unsupported` when the runtime has no
  /// `RuntimeOptions::cache_path`.
  ///
  /// C: `mln_runtime_run_cache_database_operation`
  void run_cache_database_operation(
    CacheDatabaseOperation operation, Completion<void> completion
  ) const;

  /// Measures the runtime's cache database, in bytes.
  ///
  /// C: `mln_runtime_get_cache_size`
  void get_cache_size(Completion<std::uint64_t> completion) const;

  /// Reads the runtime's info; see `Runtime::dispose()`.
  ///
  /// C: `mln_runtime_get_info`
  [[nodiscard]] RuntimeInfo get_info() const;

  /// Reads the runtime's info once its pending commands have run.
  ///
  /// Completion errors:
  /// - `Errc::cancelled` when the runtime is released first.
  ///
  /// C: `mln_runtime_read_info`
  void read_info(Completion<RuntimeInfo> completion) const;

  /// Replaces the runtime's cache database with a `RuntimeInfo::snapshot`.
  ///
  /// C: `mln_runtime_restore`
  void restore(std::span<const std::uint8_t> snapshot) const;

  /// Names the runtime in its log messages, and shares `registry`'s plugins.
  ///
  /// C: `mln_runtime_set_label`
  void set_label(std::string_view label, const Registry& registry) const;

  /// Hands the runtime's maps to `other` and releases the runtime.
  ///
  /// The call ends the object whatever it returns.
  ///
  /// The call ends `other` whatever it returns.
  ///
  /// C: `mln_runtime_merge_into`
  void merge_into(Runtime other) &&;

  /// Opens a view of the runtime's cache database.
  ///
  /// C: `mln_runtime_begin_cache_view`
  [[nodiscard]] CacheView begin_cache_view() const;

  /// Takes over `registry`'s plugins, if there is one.
  ///
  /// The call ends `registry` whatever it returns.
  ///
  /// C: `mln_runtime_take`
  void take(const Registry* registry) const;

  /// Creates a map on `surface`, a union of another module.
  ///
  /// C: `mln_runtime_create_map`
  [[nodiscard]] Map create_map(const Surface& surface) const;

  /// Filters the runtime's requests.
  ///
  /// C: `mln_runtime_set_request_filter`
  void set_request_filter(const RequestHandler& handler) const;

  /// Creates work as `HostWork::HostWork()` does, whose requests a filter
  /// checks until the work ends.
  ///
  /// Errors:
  /// - `Errc::invalid_argument` when `services` is the largest count, which no
  ///   service can count past.
  ///
  /// C: `mln_runtime_create_work`
  [[nodiscard]] HostWork create_work(
    std::uint32_t services, const RequestHandler& handler
  ) const;

  /// Adds headers to the runtime's requests.
  ///
  /// C: `mln_runtime_set_header_source`
  void set_header_source(const HeaderSourcing& source) const;

  /// Prefetches tiles as `PrefetchOptions` say.
  ///
  /// C: `mln_runtime_prefetch`
  void prefetch(const PrefetchOptions& options = {}) const;

  /// Watches the runtime's cache as `WatchOptions` say.
  ///
  /// C: `mln_runtime_watch`
  void watch(const WatchOptions& options = {}) const;

  /// Rewrites the URLs of the runtime's requests.
  ///
  /// C: `mln_runtime_set_url_rewriter`
  void set_url_rewriter(const UrlRewriting& rewriting) const;

  /// Asks about each of the runtime's requests.
  ///
  /// Errors:
  /// - `Errc::invalid_state` when `questioner`'s queue was released.
  ///
  /// C: `mln_runtime_set_request_callback`
  void set_request_callback(const RequestQuestioner& questioner) const;

  /// Sends the runtime's events to a handler.
  ///
  /// Errors:
  /// - `Errc::invalid_state` when `handler`'s queue was released.
  ///
  /// `completion` may be empty when the caller doesn't need the result.
  ///
  /// C: `mln_runtime_set_event_handler`
  void set_event_handler(
    const RuntimeEventHandler& handler, Completion<void> completion = {}
  ) const;

  /// Stops sending the runtime's events.
  ///
  /// `completion` may be empty when the caller doesn't need the result.
  ///
  /// C: `mln_runtime_clear_event_handler`
  void clear_event_handler(Completion<void> completion = {}) const;

  /// Limits the runtime's cache database to `bytes`.
  ///
  /// `completion` may be empty when the caller doesn't need the result.
  ///
  /// C: `mln_runtime_set_cache_limit`
  void set_cache_limit(
    std::uint64_t bytes, Completion<void> completion = {}
  ) const;

  /// Finds the region named `name`, if there is one.
  ///
  /// C: `mln_runtime_find_region`
  void find_region(
    std::string_view name, Completion<std::optional<Region>> completion
  ) const;

  /// Lists the runtime's regions once its pending commands have run.
  ///
  /// C: `mln_runtime_list_regions`
  void list_regions(Completion<std::vector<Region>> completion) const;

  /// Reads the runtime's settings, as JSON.
  ///
  /// C: `mln_runtime_read_settings`
  void read_settings(Completion<std::string> completion) const;

  /// The regions that the runtime knows of now.
  ///
  /// C: `mln_runtime_regions`
  [[nodiscard]] std::vector<Region> regions() const;

  /// The regions that the runtime's last download fetched.
  ///
  /// C: `mln_runtime_get_last_batch`
  [[nodiscard]] RegionBatch get_last_batch() const;

  /// The zoom levels that the runtime downloads.
  ///
  /// C: `mln_runtime_get_zoom_levels`
  [[nodiscard]] ZoomLevels get_zoom_levels() const;

  /// Downloads `levels` from now on.
  ///
  /// C: `mln_runtime_download_zoom_levels`
  void download_zoom_levels(const ZoomLevels& levels) const;

  /// The size of each region of `ids` in the cache database, in bytes.
  ///
  /// The result holds as many values as `ids`.
  ///
  /// C: `mln_runtime_measure_regions`
  [[nodiscard]] std::vector<std::uint64_t> measure_regions(
    std::span<const std::int64_t> ids
  ) const;

  /// Makes a request of `url`, which the runtime's `UrlRewriter` rewrites, its
  /// `RequestFilter` allows or not, with the headers of its `HeaderSource`, and
  /// which its `RequestCallback` asks about.
  ///
  /// Errors:
  /// - `Errc::not_found` when the filter doesn't allow the request.
  ///
  /// C: `mln_runtime_request`
  void request(std::string_view url) const;

  /// Sets the least severity that the runtime's maps log.
  ///
  /// C: `mln_runtime_set_log_severity`
  void set_log_severity(LogSeverity severity) const;

  /// Takes over `handle`, which the object then tears down.
  Runtime(Adopt /*tag*/, mln_runtime handle) noexcept : handle_(handle) {}

  /// The C API's handle, or the null handle once the object is moved or
  /// ended.
  [[nodiscard]] mln_runtime handle() const noexcept { return handle_.get(); }

  /// Gives up the C API's handle without tearing it down.
  [[nodiscard]] mln_runtime into_handle() && noexcept {
    return handle_.release();
  }

 private:
  static void teardown(mln_runtime handle) noexcept;

  using Handle = detail::UniqueHandle<mln_runtime, &teardown>;
  Handle handle_;
};

/// A request filter, for `Runtime::set_request_filter()`.
///
/// C: `mln_request_handler`
struct RequestHandler {
  using c_type = mln_request_handler;

  /// The callback that the library calls, or none for the rules that follow,
  /// which stand in for it.
  RequestFilter callback;
  std::vector<std::string> allowed_hosts;

  /// The C value of the registration, whose user data, which holds a copy of
  /// the callback, `arena` holds until the call that takes it commits it.
  [[nodiscard]] mln_request_handler to_c(Arena& arena) const;
};

/// A header of a request.
///
/// C: `mln_request_header`
struct RequestHeader {
  using c_type = mln_request_header;

  std::string name;
  std::string value;

  /// The C value of the record, which points into its text and lists.
  [[nodiscard]] mln_request_header to_c() const;

  friend bool operator==(const RequestHeader&, const RequestHeader&) = default;
};

/// A header source, for `Runtime::set_header_source()`.
///
/// C: `mln_header_sourcing`
struct HeaderSourcing {
  using c_type = mln_header_sourcing;

  /// The callback that the library calls, or none for the rules that follow,
  /// which stand in for it.
  HeaderSource callback;
  /// The headers, in order.
  std::vector<RequestHeader> headers;

  /// The C value of the registration, whose user data, which holds a copy of
  /// the callback, `arena` holds until the call that takes it commits it.
  [[nodiscard]] mln_header_sourcing to_c(Arena& arena) const;
};

/// A query parameter that a `RewriteRule` adds to a URL.
///
/// C: `mln_query_parameter`
struct QueryParameter {
  using c_type = mln_query_parameter;

  std::string name;
  std::string value;

  /// The C value of the record, which points into its text and lists.
  [[nodiscard]] mln_query_parameter to_c() const;

  friend bool operator==(const QueryParameter&, const QueryParameter&) =
    default;
};

/// Query parameters to add to the URLs that start with a prefix.
///
/// C: `mln_rewrite_rule`
struct RewriteRule {
  using c_type = mln_rewrite_rule;

  /// The start of the URLs to rewrite, as `https://example.com/` covers
  /// `https://example.com/*`.
  std::string prefix;
  /// The parameters, in order.
  std::vector<QueryParameter> parameters;

  /// The C value of the record, which points into its text and lists, and
  /// into `arena`'s memory.
  [[nodiscard]] mln_rewrite_rule to_c(Arena& arena) const;

  friend bool operator==(const RewriteRule&, const RewriteRule&) = default;
};

/// A URL rewriter, for `Runtime::set_url_rewriter()`.
///
/// C: `mln_url_rewriting`
struct UrlRewriting {
  using c_type = mln_url_rewriting;

  /// The callback that the library calls, or none for the rules that follow,
  /// which stand in for it.
  UrlRewriter callback;
  std::vector<RewriteRule> rules;

  /// The C value of the registration, whose user data, which holds a copy of
  /// the callback, `arena` holds until the call that takes it commits it.
  [[nodiscard]] mln_url_rewriting to_c(Arena& arena) const;
};

/// A question about a request, which its host answers, or drops for the default
/// answer: the request goes ahead.
///
/// Destroying the object releases it.
///
/// C: `mln_request_question`
class RequestQuestion {
 public:
  using c_type = mln_request_question;

  /// Stops the request.
  ///
  /// C: `mln_request_question_block`
  void block() const;

  /// Takes over `handle`, which the object then tears down.
  RequestQuestion(Adopt /*tag*/, mln_request_question handle) noexcept
      : handle_(handle) {}

  /// The C API's handle, or the null handle once the object is moved or
  /// ended.
  [[nodiscard]] mln_request_question handle() const noexcept {
    return handle_.get();
  }

  /// Gives up the C API's handle without tearing it down.
  [[nodiscard]] mln_request_question into_handle() && noexcept {
    return handle_.release();
  }

 private:
  static void teardown(mln_request_question handle) noexcept;

  using Handle = detail::UniqueHandle<mln_request_question, &teardown>;
  Handle handle_;
};

/// What a `RequestCallback` learns of a request.
///
/// C: `mln_request_info`
struct RequestInfo {
  using c_type = mln_request_info;

  std::string url;
  /// The zoom levels that the runtime downloads.
  ZoomLevels levels;

  /// The value of `raw`, the C form of one, with a copy of its text and lists.
  [[nodiscard]] static RequestInfo from_c(const mln_request_info& raw);

  friend bool operator==(const RequestInfo&, const RequestInfo&) = default;
};

/// A runtime's request questioner, for `Runtime::set_request_callback()`, whose
/// callback is none to stop asking.
///
/// C: `mln_request_questioner`
struct RequestQuestioner {
  using c_type = mln_request_questioner;

  /// The callback that the library calls, or none.
  RequestCallback callback;
  /// The queue whose dispatch runs the callback, or null to run it on the
  /// library's threads.
  const DeliveryQueue* queue = nullptr;

  /// The C value of the registration, whose user data, which holds a copy of
  /// the callback, `arena` holds until the call that takes it commits it.
  [[nodiscard]] mln_request_questioner to_c(Arena& arena) const;
};

/// Something that happened to a runtime.
///
/// C: `mln_runtime_event`
struct RuntimeEvent {
  using c_type = mln_runtime_event;

  /// The id of the region that the event concerns.
  std::int64_t region{};
  std::string message;
  /// The zoom levels that the region downloads.
  ZoomLevels levels;

  /// The value of `raw`, the C form of one, with a copy of its text and lists.
  [[nodiscard]] static RuntimeEvent from_c(const mln_runtime_event& raw);

  friend bool operator==(const RuntimeEvent&, const RuntimeEvent&) = default;
};

/// A runtime's event handler, for `Runtime::set_event_handler()`.
///
/// C: `mln_runtime_event_handler`
struct RuntimeEventHandler {
  using c_type = mln_runtime_event_handler;

  /// The callback that the library calls.
  RuntimeEventCallback callback;
  /// The queue whose dispatch runs the callback, or null to run it on the
  /// library's threads.
  const DeliveryQueue* queue = nullptr;

  /// The C value of the registration, whose user data, which holds a copy of
  /// the callback, `arena` holds until the call that takes it commits it.
  [[nodiscard]] mln_runtime_event_handler to_c(Arena& arena) const;
};

/// Work that a host runs on a thread of its own, which only its service
/// finishes.
///
/// Destroying the object disposes of it, which finishes its teardown in the
/// background: `release()` tears it down in order, and completes once the
/// teardown finishes.
///
/// C: `mln_host_work`
class HostWork {
 public:
  using c_type = mln_host_work;

  /// Creates work that no thread has serviced yet, whose count of services
  /// starts at `services`.
  ///
  /// C: `mln_host_work_new`
  explicit HostWork(std::uint32_t services);

  /// Ends the work once a service runs what it left.
  ///
  /// C: `mln_host_work_release`
  void release(Completion<void> completion) const;

  /// Ends the work in the background, once a service runs what it left.
  ///
  /// The functions that take the object after a release take it until the
  /// teardown that this starts ends. A dispose while a release or dispose is
  /// pending leaves the object to that teardown.
  ///
  /// C: `mln_host_work_dispose`
  void dispose() const;

  /// Runs the work that's ready, and finishes a pending release or dispose; the
  /// result is how many services ran.
  ///
  /// The object belongs to the first thread that calls one of its thread-bound
  /// functions, until it's destroyed: a call from another thread fails with
  /// `Errc::wrong_thread`.
  ///
  /// It takes the object while a release or dispose of it is pending, until the
  /// teardown that it started ends.
  ///
  /// C: `mln_host_work_service`
  [[nodiscard]] std::uint32_t service() const;

  /// How many services ran.
  ///
  /// The object belongs to the first thread that calls one of its thread-bound
  /// functions, until it's destroyed: a call from another thread fails with
  /// `Errc::wrong_thread`.
  ///
  /// C: `mln_host_work_get_service_count`
  [[nodiscard]] std::uint32_t get_service_count() const;

  /// Takes over `handle`, which the object then tears down.
  HostWork(Adopt /*tag*/, mln_host_work handle) noexcept : handle_(handle) {}

  /// The C API's handle, or the null handle once the object is moved or
  /// ended.
  [[nodiscard]] mln_host_work handle() const noexcept { return handle_.get(); }

  /// Gives up the C API's handle without tearing it down.
  [[nodiscard]] mln_host_work into_handle() && noexcept {
    return handle_.release();
  }

 private:
  static void teardown(mln_host_work handle) noexcept;

  using Handle = detail::UniqueHandle<mln_host_work, &teardown>;
  Handle handle_;
};

/// A point on the map.
///
/// C: `mln_lat_lng`
struct LatLng {
  using c_type = mln_lat_lng;

  double latitude{};
  double longitude{};

  /// The C value of the record, which points into its text and lists.
  [[nodiscard]] mln_lat_lng to_c() const;

  /// The value of `raw`, the C form of one, with a copy of its text and lists.
  [[nodiscard]] static LatLng from_c(const mln_lat_lng& raw);

  friend bool operator==(const LatLng&, const LatLng&) = default;
};

/// Space around the map's center, in pixels.
///
/// C: `mln_edges`
struct Edges {
  using c_type = mln_edges;

  std::optional<double> top;
  std::optional<double> bottom;

  /// The C value of the options, which points into its text and lists.
  [[nodiscard]] mln_edges to_c() const;

  /// The value of `raw`, the C form of one, with a copy of its text and lists.
  [[nodiscard]] static Edges from_c(const mln_edges& raw);

  friend bool operator==(const Edges&, const Edges&) = default;
};

/// Where a map draws.
///
/// C: `mln_surface`
class Surface {
 public:
  using c_type = mln_surface;

  /// The kind of a surface.
  ///
  /// C: `mln_surface_kind`
  enum class Kind : std::uint32_t {
    detached = MLN_SURFACE_KIND_DETACHED,
    anchored = MLN_SURFACE_KIND_ANCHORED,
  };

  /// Nowhere, until it gets a surface.
  struct Detached {
    static constexpr Kind kind = Kind::detached;

    friend bool operator==(const Detached&, const Detached&) = default;
  };

  /// Around a point.
  struct Anchored {
    static constexpr Kind kind = Kind::anchored;

    LatLng value;

    friend bool operator==(const Anchored&, const Anchored&) = default;
  };

  using Variant = std::variant<Detached, Anchored>;

  /// A surface of the first kind.
  Surface() = default;
  // NOLINTNEXTLINE(*-explicit-constructor)
  Surface(Detached alternative) : value_(std::move(alternative)) {}
  // NOLINTNEXTLINE(*-explicit-constructor)
  Surface(Anchored alternative) : value_(std::move(alternative)) {}

  /// The union's kind.
  [[nodiscard]] Kind kind() const noexcept {
    return std::visit(
      [](const auto& alternative) { return alternative.kind; }, value_
    );
  }

  /// The union's value: one of its kinds' structs.
  [[nodiscard]] const Variant& value() const noexcept { return value_; }

  /// The value of kind `Alternative`, or null when the union is of another.
  template <class Alternative>
  [[nodiscard]] const Alternative* get_if() const noexcept {
    return std::get_if<Alternative>(&value_);
  }

  /// The C value of the union, which points into its text and lists.
  [[nodiscard]] mln_surface to_c() const;

  /// The value of `raw`, the C form of one, with a copy of its text and lists.
  /// Throws `Errc::failed` for a kind that this binding doesn't know, of a
  /// newer library's.
  [[nodiscard]] static Surface from_c(const mln_surface& raw);

  friend bool operator==(const Surface&, const Surface&) = default;

 private:
  Variant value_;
};

/// How the camera moves.
///
/// C: `mln_camera_options`
struct CameraOptions {
  using c_type = mln_camera_options;

  /// Where the camera looks, or none to keep its center.
  std::optional<LatLng> center;
  Edges padding;
  /// Where the map draws from now on, or none to keep its surface.
  std::optional<Surface> surface;

  /// The C value of the options, which points into its text and lists.
  [[nodiscard]] mln_camera_options to_c() const;

  /// The value of `raw`, the C form of one, with a copy of its text and lists.
  /// Throws `Errc::failed` for a kind of union that this binding doesn't know,
  /// of a newer library's.
  [[nodiscard]] static CameraOptions from_c(const mln_camera_options& raw);

  friend bool operator==(const CameraOptions&, const CameraOptions&) = default;
};

/// How the camera is padded, each setting given or kept.
///
/// C: `mln_padding_options`
struct PaddingOptions {
  using c_type = mln_padding_options;

  /// The camera's padding.
  std::optional<Edges> edges;
  /// The zooms at which the padding applies, of which the map keeps the first
  /// as its zoom.
  std::optional<std::vector<double>> zooms;

  /// The C value of the options, which points into its text and lists.
  [[nodiscard]] mln_padding_options to_c() const;

  friend bool operator==(const PaddingOptions&, const PaddingOptions&) =
    default;
};

/// What a source reports about itself.
///
/// C: `mln_source_state`
struct SourceState {
  using c_type = mln_source_state;

  /// The zoom that the source has loaded, if any.
  std::optional<double> zoom;
  /// Why the source failed, or none.
  std::optional<Errc> error;

  /// The value of `raw`, the C form of one, with a copy of its text and lists.
  [[nodiscard]] static SourceState from_c(const mln_source_state& raw);

  friend bool operator==(const SourceState&, const SourceState&) = default;
};

/// A map.
///
/// Destroying the object releases it.
///
/// C: `mln_map`
class Map {
 public:
  using c_type = mln_map;

  /// Creates a map.
  ///
  /// C: `mln_map_new`
  explicit Map(const Surface& surface);

  /// Moves the camera.
  ///
  /// C: `mln_map_jump_to`
  void jump_to(const CameraOptions& options = {}) const;

  /// Pads the camera as `PaddingOptions` say.
  ///
  /// C: `mln_map_pad`
  void pad(const PaddingOptions& options = {}) const;

  /// Centers the map, or keeps its center for none, at a zoom, or its zoom for
  /// none, and shows overlays, or keeps its overlays for none.
  ///
  /// C: `mln_map_set_center`
  void set_center(
    const std::optional<LatLng>& center, std::optional<double> zoom,
    std::optional<DebugOverlays> overlays
  ) const;

  /// Reads the map's center.
  ///
  /// C: `mln_map_get_center`
  [[nodiscard]] LatLng get_center() const;

  /// Reads the map's zoom, if it has one.
  ///
  /// C: `mln_map_get_zoom`
  [[nodiscard]] std::optional<double> get_zoom() const;

  /// Reads the overlays that the map shows.
  ///
  /// C: `mln_map_get_debug`
  [[nodiscard]] DebugOverlays get_debug() const;

  /// Reads a source's state, or none when the map has no such source.
  ///
  /// C: `mln_map_get_source_state`
  [[nodiscard]] std::optional<SourceState> get_source_state(
    std::string_view id
  ) const;

  /// Reads where the map draws.
  ///
  /// Errors:
  /// - `Errc::failed` when the result holds a kind of union that this binding
  ///   doesn't know, of a newer library's.
  ///
  /// C: `mln_map_get_surface`
  [[nodiscard]] Surface get_surface() const;

  /// Reads how the camera was last moved, as `Map::jump_to()` takes it.
  ///
  /// Errors:
  /// - `Errc::failed` when the result holds a kind of union that this binding
  ///   doesn't know, of a newer library's.
  ///
  /// C: `mln_map_get_camera`
  [[nodiscard]] CameraOptions get_camera() const;

  /// Reads how the camera was last moved, as `Map::get_camera()` does, once the
  /// map has applied its earlier commands.
  ///
  /// C: `mln_map_read_camera`
  void read_camera(Completion<CameraOptions> completion) const;

  /// Reads what the map shows and follows.
  ///
  /// Errors:
  /// - `Errc::failed` when the result holds a kind of union that this binding
  ///   doesn't know, of a newer library's.
  ///
  /// The objects that the result names stay valid until the next call of this
  /// function on this object, from any thread, or until the object is
  /// destroyed.
  ///
  /// C: `mln_map_get_status`
  [[nodiscard]] MapStatus get_status() const;

  /// Reads the map that this one follows, if any.
  ///
  /// C: `mln_map_get_leader`
  [[nodiscard]] std::optional<Map> get_leader() const;

  /// Follows another map, or stops following for none.
  ///
  /// C: `mln_map_follow`
  void follow(const Map* leader) const;

  /// Draws into a window from now on.
  ///
  /// C: `mln_map_set_window`
  void set_window(const NativeWindow& window) const;

  /// Reads the window that the map draws into.
  ///
  /// Errors:
  /// - `Errc::not_found` when the map has no window.
  ///
  /// C: `mln_map_get_window`
  [[nodiscard]] NativeWindow get_window() const;

  /// Lends the map's next frame, drawn into `images`, or none while the map has
  /// no surface to draw.
  ///
  /// C: `mln_map_acquire_frame`
  [[nodiscard]] std::optional<Frame> acquire_frame(
    const FrameImages& images
  ) const;

  /// Takes over `handle`, which the object then tears down.
  Map(Adopt /*tag*/, mln_map handle) noexcept : handle_(handle) {}

  /// The C API's handle, or the null handle once the object is moved or
  /// ended.
  [[nodiscard]] mln_map handle() const noexcept { return handle_.get(); }

  /// Gives up the C API's handle without tearing it down.
  [[nodiscard]] mln_map into_handle() && noexcept { return handle_.release(); }

 private:
  static void teardown(mln_map handle) noexcept;

  using Handle = detail::UniqueHandle<mln_map, &teardown>;
  Handle handle_;
};

/// What a map shows and follows.
///
/// C: `mln_map_status`
struct MapStatus {
  using c_type = mln_map_status;

  /// Where the map draws.
  Surface surface;
  /// The map that this one follows, if any.
  std::optional<Borrowed<Map>> leader;

  /// The value of `raw`, the C form of one, with a copy of its text and lists.
  /// Throws `Errc::failed` for a kind of union that this binding doesn't know,
  /// of a newer library's.
  [[nodiscard]] static MapStatus from_c(const mln_map_status& raw);

  friend bool operator==(const MapStatus&, const MapStatus&) = default;
};

/// A window of the host's that a map draws into, by its platform's objects.
///
/// C: `mln_native_window`
struct NativeWindow {
  using c_type = mln_native_window;

  /// The window.
  void* window = nullptr;
  /// The window's display, or none for the platform's default one.
  void* display = nullptr;
  /// The texture that the window shows, or none.
  std::optional<std::uint32_t> texture;
  /// The canvas of the window's page, or none.
  std::optional<WebObject> canvas;

  /// The C value of the record, which points into its text and lists.
  [[nodiscard]] mln_native_window to_c() const;

  /// The value of `raw`, the C form of one, with a copy of its text and lists.
  [[nodiscard]] static NativeWindow from_c(const mln_native_window& raw);

  friend bool operator==(const NativeWindow&, const NativeWindow&) = default;
};

/// The images that a frame draws into.
///
/// C: `mln_frame_images`
struct FrameImages {
  using c_type = mln_frame_images;

  /// The image of the frame's colors.
  ImageId color{};
  /// The image of its depth, or none.
  std::optional<ImageId> depth;

  /// The C value of the record, which points into its text and lists.
  [[nodiscard]] mln_frame_images to_c() const;

  /// The value of `raw`, the C form of one, with a copy of its text and lists.
  [[nodiscard]] static FrameImages from_c(const mln_frame_images& raw);

  friend bool operator==(const FrameImages&, const FrameImages&) = default;
};

/// A frame that a map lends its host until one of its methods ends it. Dropping
/// it discards it.
///
/// Destroying the object calls `discard()`, unless `present()` or `discard()`
/// ended it.
///
/// C: `mln_frame`
class Frame {
 public:
  using c_type = mln_frame;

  /// Reads the images that the frame draws into.
  ///
  /// Only on Linux and Windows: elsewhere the library fails with
  /// `Errc::unsupported`.
  ///
  /// C: `mln_frame_get_images`
  [[nodiscard]] FrameImages get_images() const;

  /// Gives the frame back once the host has shown it `times` times.
  ///
  /// Errors:
  /// - `Errc::invalid_argument` when `times` is 0, which leaves the frame to
  /// give
  ///   back again.
  ///
  /// The call ends the object once it succeeds, and leaves it to call again
  /// after a failure.
  ///
  /// C: `mln_frame_present`
  void present(std::uint32_t times);

  /// Gives the frame back without showing it.
  ///
  /// The call ends the object once it succeeds, and leaves it to call again
  /// after a failure.
  ///
  /// C: `mln_frame_discard`
  void discard();

  /// Takes over `handle`, which the object then tears down.
  Frame(Adopt /*tag*/, mln_frame handle) noexcept : handle_(handle) {}

  /// The C API's handle, or the null handle once the object is moved or
  /// ended.
  [[nodiscard]] mln_frame handle() const noexcept { return handle_.get(); }

  /// Gives up the C API's handle without tearing it down.
  [[nodiscard]] mln_frame into_handle() && noexcept {
    return handle_.release();
  }

 private:
  static void teardown(mln_frame handle) noexcept;

  using Handle = detail::UniqueHandle<mln_frame, &teardown>;
  Handle handle_;
};

inline mln_log_handler LogHandler::to_c(Arena& arena) const {
  mln_log_handler raw{};
  raw.size = sizeof(raw);
  if (callback) {
    raw.callback = [](
                     void* user_data, mln_log_severity severity,
                     const int64_t* code, mln_buffer_view message
                   ) noexcept {
      const auto& callback = detail::unbox<LogCallback>(user_data);
      detail::invoke(
        callback, static_cast<LogSeverity>(severity),
        detail::optional_from<std::int64_t>(code), detail::text(message)
      );
    };
    raw.user_data = arena.hold(detail::box(callback));
    raw.release_user_data = detail::release_user_data;
  }
  raw.queue = detail::queue_of(queue);
  raw.platform_severities = platform_severities.to_c();
  return raw;
}

inline RuntimeInfo RuntimeInfo::from_c(const mln_runtime_info& raw) {
  return {
    .map_count = raw.map_count,
    .cache_path = detail::optional_string(raw.cache_path),
    .snapshot = detail::list<std::uint8_t>(raw.snapshot, raw.snapshot_size),
  };
}

inline Region Region::from_c(const mln_region& raw) {
  return {
    .id = raw.id,
    .name = std::string(detail::text(raw.name)),
  };
}

inline RegionBatch RegionBatch::from_c(const mln_region_batch& raw) {
  return {
    .regions =
      detail::list<Region>(raw.regions, raw.region_count, raw.region_size),
  };
}

inline mln_zoom_levels ZoomLevels::to_c() const {
  mln_zoom_levels raw{};
  raw.level_count =
    levels.to_c(raw.levels, [](const auto& item) { return item; });
  return raw;
}

inline ZoomLevels ZoomLevels::from_c(const mln_zoom_levels& raw) {
  return {
    .levels = FixedList<std::uint16_t, MLN_MAX_ZOOM_LEVELS>::from_c(
      raw.levels, raw.level_count
    ),
  };
}

inline Registry Registry::load(
  std::string_view path, Completion<void> completion
) {
  Arena arena;
  mln_registry out{};
  const mln_completion raw_completion = std::move(completion).to_c(arena);
  detail::call(mln_registry_load, detail::view(path), &out, &raw_completion);
  arena.commit();
  return Registry(adopt, out);
}

inline void Registry::teardown(mln_registry handle) noexcept {
  mln_registry_release(handle);
}

inline void CacheView::teardown(mln_cache_view handle) noexcept {
  mln_runtime_cache_view_end(handle);
}

inline mln_priority_picking PriorityPicking::to_c(Arena& arena) const {
  mln_priority_picking raw{};
  raw.size = sizeof(raw);
  if (callback) {
    raw.callback = [](
                     void* user_data, mln_buffer_view url, uint32_t* out_result
                   ) noexcept -> mln_status {
      const auto& callback = detail::unbox<PriorityPicker>(user_data);
      try {
        const std::uint32_t result = callback(detail::text(url));
        *out_result = result;
        return MLN_STATUS_OK;
      } catch (...) {
        return MLN_STATUS_NATIVE_ERROR;
      }
    };
    raw.user_data = arena.hold(detail::box(callback));
    raw.release_user_data = detail::release_user_data;
  }
  return raw;
}

inline mln_prefetch_options PrefetchOptions::to_c(Arena& arena) const {
  mln_prefetch_options raw{};
  raw.size = sizeof(raw);
  raw.picker = picker ? arena.keep(picker->to_c(arena)) : nullptr;
  if (limit) {
    raw.fields |= MLN_PREFETCH_OPTION_LIMIT;
    raw.limit = (*limit);
  }
  return raw;
}

inline mln_runtime_options RuntimeOptions::to_c(Arena& arena) const {
  mln_runtime_options raw{};
  raw.size = sizeof(raw);
  raw.cache_path = detail::view(cache_path);
  raw.registry = detail::handle_of(registry);
  if (maximum_cache_size) {
    raw.fields |= MLN_RUNTIME_OPTION_MAXIMUM_CACHE_SIZE;
    raw.maximum_cache_size = (*maximum_cache_size);
  }
  raw.tags =
    arena.list(tags, [](const auto& item) { return detail::view(item); });
  raw.tag_count = tags.size();
  raw.statuses = statuses.data();
  raw.status_count = statuses.size();
  raw.stretch_x = stretch_x.data();
  raw.stretch_x_count = stretch_x.size();
  return raw;
}

inline mln_watch_options WatchOptions::to_c(Arena& arena) const {
  mln_watch_options raw{};
  raw.size = sizeof(raw);
  raw.wake = detail::wake_to_c(wake, arena);
  if (interval) {
    raw.fields |= MLN_WATCH_OPTION_INTERVAL;
    raw.interval = (*interval);
  }
  return raw;
}

inline Runtime::Runtime(const RuntimeOptions& options) {
  Arena arena;
  const mln_runtime_options raw_options = options.to_c(arena);
  mln_runtime out{};
  detail::call(mln_runtime_new, &raw_options, &out);
  arena.commit();
  handle_ = Handle(out);
}

inline void Runtime::release(Completion<void> completion) const {
  Arena arena;
  const mln_completion raw_completion = std::move(completion).to_c(arena);
  detail::call(mln_runtime_release, handle(), &raw_completion);
  arena.commit();
}

inline void Runtime::dispose() const {
  detail::call(mln_runtime_dispose, handle());
}

inline void Runtime::run_cache_database_operation(
  CacheDatabaseOperation operation, Completion<void> completion
) const {
  Arena arena;
  const mln_completion raw_completion = std::move(completion).to_c(arena);
  detail::call(
    mln_runtime_run_cache_database_operation, handle(),
    static_cast<mln_cache_database_operation>(operation), &raw_completion
  );
  arena.commit();
}

inline void Runtime::get_cache_size(
  Completion<std::uint64_t> completion
) const {
  Arena arena;
  const mln_completion raw_completion = std::move(completion).to_c(arena);
  detail::call(mln_runtime_get_cache_size, handle(), &raw_completion);
  arena.commit();
}

inline RuntimeInfo Runtime::get_info() const {
  mln_runtime_info out{};
  out.size = sizeof(out);
  detail::call(mln_runtime_get_info, handle(), &out);
  return RuntimeInfo::from_c(out);
}

inline void Runtime::read_info(Completion<RuntimeInfo> completion) const {
  Arena arena;
  const mln_completion raw_completion = std::move(completion).to_c(arena);
  detail::call(mln_runtime_read_info, handle(), &raw_completion);
  arena.commit();
}

inline void Runtime::restore(std::span<const std::uint8_t> snapshot) const {
  detail::call(mln_runtime_restore, handle(), snapshot.data(), snapshot.size());
}

inline void Runtime::set_label(
  std::string_view label, const Registry& registry
) const {
  detail::call(
    mln_runtime_set_label, handle(), detail::view(label), registry.handle()
  );
}

inline void Runtime::merge_into(Runtime other) && {
  const mln_runtime handle = handle_.release();
  detail::call(mln_runtime_merge_into, handle, std::move(other).into_handle());
}

inline CacheView Runtime::begin_cache_view() const {
  mln_cache_view out{};
  detail::call(mln_runtime_begin_cache_view, handle(), &out);
  return CacheView(adopt, out);
}

inline void Runtime::take(const Registry* registry) const {
  detail::call(mln_runtime_take, handle(), detail::handle_of(registry));
}

inline Map Runtime::create_map(const Surface& surface) const {
  const mln_surface raw_surface = surface.to_c();
  mln_map out{};
  detail::call(mln_runtime_create_map, handle(), &raw_surface, &out);
  return Map(adopt, out);
}

inline void Runtime::set_request_filter(const RequestHandler& handler) const {
  Arena arena;
  const mln_request_handler raw_handler = handler.to_c(arena);
  detail::call(mln_runtime_set_request_filter, handle(), &raw_handler);
  arena.commit();
}

inline HostWork Runtime::create_work(
  std::uint32_t services, const RequestHandler& handler
) const {
  Arena arena;
  const mln_request_handler raw_handler = handler.to_c(arena);
  mln_host_work out{};
  detail::call(mln_runtime_create_work, handle(), services, &raw_handler, &out);
  arena.commit();
  return HostWork(adopt, out);
}

inline void Runtime::set_header_source(const HeaderSourcing& source) const {
  Arena arena;
  const mln_header_sourcing raw_source = source.to_c(arena);
  detail::call(mln_runtime_set_header_source, handle(), &raw_source);
  arena.commit();
}

inline void Runtime::prefetch(const PrefetchOptions& options) const {
  Arena arena;
  const mln_prefetch_options raw_options = options.to_c(arena);
  detail::call(mln_runtime_prefetch, handle(), &raw_options);
  arena.commit();
}

inline void Runtime::watch(const WatchOptions& options) const {
  Arena arena;
  const mln_watch_options raw_options = options.to_c(arena);
  detail::call(mln_runtime_watch, handle(), &raw_options);
  arena.commit();
}

inline void Runtime::set_url_rewriter(const UrlRewriting& rewriting) const {
  Arena arena;
  const mln_url_rewriting raw_rewriting = rewriting.to_c(arena);
  detail::call(mln_runtime_set_url_rewriter, handle(), &raw_rewriting);
  arena.commit();
}

inline void Runtime::set_request_callback(
  const RequestQuestioner& questioner
) const {
  Arena arena;
  const mln_request_questioner raw_questioner = questioner.to_c(arena);
  detail::call(mln_runtime_set_request_callback, handle(), &raw_questioner);
  arena.commit();
}

inline void Runtime::set_event_handler(
  const RuntimeEventHandler& handler, Completion<void> completion
) const {
  Arena arena;
  const mln_runtime_event_handler raw_handler = handler.to_c(arena);
  std::optional<mln_completion> raw_completion;
  if (completion) {
    raw_completion = std::move(completion).to_c(arena);
  }
  detail::call(
    mln_runtime_set_event_handler, handle(), &raw_handler,
    raw_completion ? &*raw_completion : nullptr
  );
  arena.commit();
}

inline void Runtime::clear_event_handler(Completion<void> completion) const {
  Arena arena;
  std::optional<mln_completion> raw_completion;
  if (completion) {
    raw_completion = std::move(completion).to_c(arena);
  }
  detail::call(
    mln_runtime_clear_event_handler, handle(),
    raw_completion ? &*raw_completion : nullptr
  );
  arena.commit();
}

inline void Runtime::set_cache_limit(
  std::uint64_t bytes, Completion<void> completion
) const {
  Arena arena;
  std::optional<mln_completion> raw_completion;
  if (completion) {
    raw_completion = std::move(completion).to_c(arena);
  }
  detail::call(
    mln_runtime_set_cache_limit, handle(), bytes,
    raw_completion ? &*raw_completion : nullptr
  );
  arena.commit();
}

inline void Runtime::find_region(
  std::string_view name, Completion<std::optional<Region>> completion
) const {
  Arena arena;
  const mln_completion raw_completion = std::move(completion).to_c(arena);
  detail::call(
    mln_runtime_find_region, handle(), detail::view(name), &raw_completion
  );
  arena.commit();
}

inline void Runtime::list_regions(
  Completion<std::vector<Region>> completion
) const {
  Arena arena;
  const mln_completion raw_completion = std::move(completion).to_c(arena);
  detail::call(mln_runtime_list_regions, handle(), &raw_completion);
  arena.commit();
}

inline void Runtime::read_settings(Completion<std::string> completion) const {
  Arena arena;
  const mln_completion raw_completion = std::move(completion).to_c(arena);
  detail::call(mln_runtime_read_settings, handle(), &raw_completion);
  arena.commit();
}

inline std::vector<Region> Runtime::regions() const {
  mln_region_list out{};
  out.size = sizeof(out);
  detail::call(mln_runtime_regions, handle(), &out);
  return Strided<Region>::from_list(out).to_vector();
}

inline RegionBatch Runtime::get_last_batch() const {
  mln_region_batch out{};
  detail::call(mln_runtime_get_last_batch, handle(), &out);
  return RegionBatch::from_c(out);
}

inline ZoomLevels Runtime::get_zoom_levels() const {
  mln_zoom_levels out{};
  detail::call(mln_runtime_get_zoom_levels, handle(), &out);
  return ZoomLevels::from_c(out);
}

inline void Runtime::download_zoom_levels(const ZoomLevels& levels) const {
  detail::call(mln_runtime_download_zoom_levels, handle(), levels.to_c());
}

inline std::vector<std::uint64_t> Runtime::measure_regions(
  std::span<const std::int64_t> ids
) const {
  std::vector<uint64_t> out(ids.size());
  detail::call(
    mln_runtime_measure_regions, handle(), ids.data(), ids.size(), out.data()
  );
  return detail::list<std::uint64_t>(out.data(), out.size());
}

inline void Runtime::request(std::string_view url) const {
  detail::call(mln_runtime_request, handle(), detail::view(url));
}

inline void Runtime::set_log_severity(LogSeverity severity) const {
  detail::call(
    mln_runtime_set_log_severity, handle(),
    static_cast<mln_log_severity>(severity)
  );
}

inline void Runtime::teardown(mln_runtime handle) noexcept {
  static_cast<void>(mln_runtime_dispose(handle, nullptr));
}

inline mln_request_handler RequestHandler::to_c(Arena& arena) const {
  mln_request_handler raw{};
  raw.size = sizeof(raw);
  if (callback) {
    raw.callback = [](
                     void* user_data, mln_buffer_view url, bool* out_result
                   ) noexcept -> mln_status {
      const auto& callback = detail::unbox<RequestFilter>(user_data);
      try {
        const bool result = callback(detail::text(url));
        *out_result = result;
        return MLN_STATUS_OK;
      } catch (...) {
        return MLN_STATUS_NATIVE_ERROR;
      }
    };
    raw.user_data = arena.hold(detail::box(callback));
    raw.release_user_data = detail::release_user_data;
  }
  raw.allowed_hosts = arena.list(allowed_hosts, [](const auto& item) {
    return detail::view(item);
  });
  raw.allowed_host_count = allowed_hosts.size();
  return raw;
}

inline mln_request_header RequestHeader::to_c() const {
  mln_request_header raw{};
  raw.name = detail::view(name);
  raw.value = detail::view(value);
  return raw;
}

inline mln_header_sourcing HeaderSourcing::to_c(Arena& arena) const {
  mln_header_sourcing raw{};
  raw.size = sizeof(raw);
  if (callback) {
    raw.callback = [](
                     void* user_data, mln_buffer_view url,
                     mln_header_source_response* out_response
                   ) noexcept -> mln_status {
      const auto& callback = detail::unbox<HeaderSource>(user_data);
      try {
        const std::vector<RequestHeader> result = callback(detail::text(url));
        for (const auto& item : result) {
          const mln_request_header raw = item.to_c();
          const mln_status status =
            mln_header_source_response_push(out_response, &raw, nullptr);
          if (status != MLN_STATUS_OK) return status;
        }
        return MLN_STATUS_OK;
      } catch (...) {
        return MLN_STATUS_NATIVE_ERROR;
      }
    };
    raw.user_data = arena.hold(detail::box(callback));
    raw.release_user_data = detail::release_user_data;
  }
  raw.headers =
    arena.list(headers, [](const auto& item) { return item.to_c(); });
  raw.header_count = headers.size();
  return raw;
}

inline mln_query_parameter QueryParameter::to_c() const {
  mln_query_parameter raw{};
  raw.name = detail::view(name);
  raw.value = detail::view(value);
  return raw;
}

inline mln_rewrite_rule RewriteRule::to_c(Arena& arena) const {
  mln_rewrite_rule raw{};
  raw.size = sizeof(raw);
  raw.prefix = detail::view(prefix);
  raw.parameters =
    arena.list(parameters, [](const auto& item) { return item.to_c(); });
  raw.parameter_count = parameters.size();
  return raw;
}

inline mln_url_rewriting UrlRewriting::to_c(Arena& arena) const {
  mln_url_rewriting raw{};
  raw.size = sizeof(raw);
  if (callback) {
    raw.callback = [](
                     void* user_data, mln_buffer_view url,
                     mln_url_rewriter_response* out_response
                   ) noexcept -> mln_status {
      const auto& callback = detail::unbox<UrlRewriter>(user_data);
      try {
        const std::optional<std::string> result = callback(detail::text(url));
        const mln_buffer_view raw = detail::view(result);
        return mln_url_rewriter_response_set(out_response, raw, nullptr);
      } catch (...) {
        return MLN_STATUS_NATIVE_ERROR;
      }
    };
    raw.user_data = arena.hold(detail::box(callback));
    raw.release_user_data = detail::release_user_data;
  }
  raw.rules =
    arena.list(rules, [&](const auto& item) { return item.to_c(arena); });
  raw.rule_count = rules.size();
  raw.rule_size = sizeof(mln_rewrite_rule);
  return raw;
}

inline void RequestQuestion::block() const {
  detail::call(mln_request_question_block, handle());
}

inline void RequestQuestion::teardown(mln_request_question handle) noexcept {
  mln_request_question_release(handle);
}

inline RequestInfo RequestInfo::from_c(const mln_request_info& raw) {
  return {
    .url = std::string(detail::text(raw.url)),
    .levels = ZoomLevels::from_c(raw.levels),
  };
}

inline mln_request_questioner RequestQuestioner::to_c(Arena& arena) const {
  mln_request_questioner raw{};
  raw.size = sizeof(raw);
  if (callback) {
    raw.callback = [](
                     void* user_data, const mln_request_info* info,
                     mln_request_question question, mln_runtime source
                   ) noexcept {
      const auto& callback = detail::unbox<RequestCallback>(user_data);
      detail::invoke(
        callback, RequestInfo::from_c(*info), RequestQuestion(adopt, question),
        *Borrowed<Runtime>(source)
      );
    };
    raw.user_data = arena.hold(detail::box(callback));
    raw.release_user_data = detail::release_user_data;
  }
  raw.queue = detail::queue_of(queue);
  return raw;
}

inline RuntimeEvent RuntimeEvent::from_c(const mln_runtime_event& raw) {
  return {
    .region = raw.region,
    .message = std::string(detail::text(raw.message)),
    .levels = ZoomLevels::from_c(raw.levels),
  };
}

inline mln_runtime_event_handler RuntimeEventHandler::to_c(Arena& arena) const {
  mln_runtime_event_handler raw{};
  raw.size = sizeof(raw);
  if (callback) {
    raw.callback =
      [](void* user_data, const mln_runtime_event_list* events) noexcept {
        const auto& callback = detail::unbox<RuntimeEventCallback>(user_data);
        detail::invoke(callback, Strided<RuntimeEvent>::from_list(*events));
      };
    raw.user_data = arena.hold(detail::box(callback));
    raw.release_user_data = detail::release_user_data;
  }
  raw.queue = detail::queue_of(queue);
  return raw;
}

inline HostWork::HostWork(std::uint32_t services) {
  mln_host_work out{};
  detail::call(mln_host_work_new, services, &out);
  handle_ = Handle(out);
}

inline void HostWork::release(Completion<void> completion) const {
  Arena arena;
  const mln_completion raw_completion = std::move(completion).to_c(arena);
  detail::call(mln_host_work_release, handle(), &raw_completion);
  arena.commit();
}

inline void HostWork::dispose() const {
  detail::call(mln_host_work_dispose, handle());
}

inline std::uint32_t HostWork::service() const {
  uint32_t out{};
  detail::call(mln_host_work_service, handle(), &out);
  return out;
}

inline std::uint32_t HostWork::get_service_count() const {
  uint32_t out{};
  detail::call(mln_host_work_get_service_count, handle(), &out);
  return out;
}

inline void HostWork::teardown(mln_host_work handle) noexcept {
  static_cast<void>(mln_host_work_dispose(handle, nullptr));
}

inline mln_lat_lng LatLng::to_c() const {
  mln_lat_lng raw{};
  raw.latitude = latitude;
  raw.longitude = longitude;
  return raw;
}

inline LatLng LatLng::from_c(const mln_lat_lng& raw) {
  return {
    .latitude = raw.latitude,
    .longitude = raw.longitude,
  };
}

inline mln_edges Edges::to_c() const {
  mln_edges raw{};
  if (top) {
    raw.fields |= MLN_EDGE_TOP;
    raw.top = (*top);
  }
  if (bottom) {
    raw.fields |= MLN_EDGE_BOTTOM;
    raw.bottom = (*bottom);
  }
  return raw;
}

inline Edges Edges::from_c(const mln_edges& raw) {
  return {
    .top = (raw.fields & MLN_EDGE_TOP) != 0 ? std::optional<double>(raw.top)
                                            : std::nullopt,
    .bottom = (raw.fields & MLN_EDGE_BOTTOM) != 0
                ? std::optional<double>(raw.bottom)
                : std::nullopt,
  };
}

inline mln_surface Surface::to_c() const {
  mln_surface raw{};
  raw.kind = static_cast<mln_surface_kind>(kind());
  if (const auto* alternative = get_if<Anchored>()) {
    raw.data.anchored = alternative->value.to_c();
  }
  return raw;
}

inline Surface Surface::from_c(const mln_surface& raw) {
  switch (raw.kind) {
    case MLN_SURFACE_KIND_DETACHED:
      return Detached{};
    case MLN_SURFACE_KIND_ANCHORED:
      return Anchored{LatLng::from_c(raw.data.anchored)};
    default:
      throw Error(
        Errc::failed,
        "the library gave a kind of surface that this binding doesn't know"
      );
  }
}

inline mln_camera_options CameraOptions::to_c() const {
  mln_camera_options raw{};
  raw.size = sizeof(raw);
  if (center) {
    raw.fields |= MLN_CAMERA_OPTION_CENTER;
    raw.center = (*center).to_c();
  }
  raw.padding = padding.to_c();
  if (surface) {
    raw.fields |= MLN_CAMERA_OPTION_SURFACE;
    raw.surface = (*surface).to_c();
  }
  return raw;
}

inline CameraOptions CameraOptions::from_c(const mln_camera_options& raw) {
  return {
    .center = (raw.fields & MLN_CAMERA_OPTION_CENTER) != 0
                ? std::optional<LatLng>(LatLng::from_c(raw.center))
                : std::nullopt,
    .padding = Edges::from_c(raw.padding),
    .surface = (raw.fields & MLN_CAMERA_OPTION_SURFACE) != 0
                 ? std::optional<Surface>(Surface::from_c(raw.surface))
                 : std::nullopt,
  };
}

inline mln_padding_options PaddingOptions::to_c() const {
  mln_padding_options raw{};
  raw.size = sizeof(raw);
  if (edges) {
    raw.fields |= MLN_PADDING_OPTION_EDGES;
    raw.edges = (*edges).to_c();
  }
  if (zooms) {
    raw.fields |= MLN_PADDING_OPTION_ZOOMS;
    raw.zooms = (*zooms).data();
    raw.zoom_count = zooms->size();
  }
  return raw;
}

inline SourceState SourceState::from_c(const mln_source_state& raw) {
  return {
    .zoom = (raw.fields & MLN_SOURCE_STATE_ZOOM) != 0
              ? std::optional<double>(raw.zoom)
              : std::nullopt,
    .error = detail::optional_errc(raw.error),
  };
}

inline Map::Map(const Surface& surface) {
  const mln_surface raw_surface = surface.to_c();
  mln_map out{};
  detail::call(mln_map_new, &raw_surface, &out);
  handle_ = Handle(out);
}

inline void Map::jump_to(const CameraOptions& options) const {
  const mln_camera_options raw_options = options.to_c();
  detail::call(mln_map_jump_to, handle(), &raw_options);
}

inline void Map::pad(const PaddingOptions& options) const {
  const mln_padding_options raw_options = options.to_c();
  detail::call(mln_map_pad, handle(), &raw_options);
}

inline void Map::set_center(
  const std::optional<LatLng>& center, std::optional<double> zoom,
  std::optional<DebugOverlays> overlays
) const {
  std::optional<mln_lat_lng> raw_center;
  if (center) {
    raw_center = (*center).to_c();
  }
  std::optional<mln_debug_overlay_flags> raw_overlays;
  if (overlays) {
    raw_overlays = (*overlays).to_c();
  }
  detail::call(
    mln_map_set_center, handle(), raw_center ? &*raw_center : nullptr,
    zoom ? &*zoom : nullptr, raw_overlays ? &*raw_overlays : nullptr
  );
}

inline LatLng Map::get_center() const {
  mln_lat_lng out{};
  detail::call(mln_map_get_center, handle(), &out);
  return LatLng::from_c(out);
}

inline std::optional<double> Map::get_zoom() const {
  double out{};
  bool has = false;
  detail::call(mln_map_get_zoom, handle(), &out, &has);
  if (!has) return std::nullopt;
  return out;
}

inline DebugOverlays Map::get_debug() const {
  mln_debug_overlay_flags out{};
  detail::call(mln_map_get_debug, handle(), &out);
  return DebugOverlays::from_c(out);
}

inline std::optional<SourceState> Map::get_source_state(
  std::string_view id
) const {
  mln_source_state out{};
  bool has = false;
  detail::call(
    mln_map_get_source_state, handle(), detail::view(id), &out, &has
  );
  if (!has) return std::nullopt;
  return SourceState::from_c(out);
}

inline Surface Map::get_surface() const {
  mln_surface out{};
  detail::call(mln_map_get_surface, handle(), &out);
  return Surface::from_c(out);
}

inline CameraOptions Map::get_camera() const {
  mln_camera_options out{};
  out.size = sizeof(out);
  detail::call(mln_map_get_camera, handle(), &out);
  return CameraOptions::from_c(out);
}

inline void Map::read_camera(Completion<CameraOptions> completion) const {
  Arena arena;
  const mln_completion raw_completion = std::move(completion).to_c(arena);
  detail::call(mln_map_read_camera, handle(), &raw_completion);
  arena.commit();
}

inline MapStatus Map::get_status() const {
  mln_map_status out{};
  out.size = sizeof(out);
  detail::call(mln_map_get_status, handle(), &out);
  return MapStatus::from_c(out);
}

inline std::optional<Map> Map::get_leader() const {
  mln_map out{};
  detail::call(mln_map_get_leader, handle(), &out);
  if (out == mln_map{}) return std::nullopt;
  return Map(adopt, out);
}

inline void Map::follow(const Map* leader) const {
  detail::call(mln_map_follow, handle(), detail::handle_of(leader));
}

inline void Map::set_window(const NativeWindow& window) const {
  const mln_native_window raw_window = window.to_c();
  detail::call(mln_map_set_window, handle(), &raw_window);
}

inline NativeWindow Map::get_window() const {
  mln_native_window out{};
  out.size = sizeof(out);
  detail::call(mln_map_get_window, handle(), &out);
  return NativeWindow::from_c(out);
}

inline std::optional<Frame> Map::acquire_frame(
  const FrameImages& images
) const {
  const mln_frame_images raw_images = images.to_c();
  mln_frame out{};
  detail::call(mln_map_acquire_frame, handle(), &raw_images, &out);
  if (out == mln_frame{}) return std::nullopt;
  return Frame(adopt, out);
}

inline void Map::teardown(mln_map handle) noexcept { mln_map_release(handle); }

inline MapStatus MapStatus::from_c(const mln_map_status& raw) {
  return {
    .surface = Surface::from_c(raw.surface),
    .leader = detail::nonzero<Borrowed<Map>>(raw.leader),
  };
}

inline mln_native_window NativeWindow::to_c() const {
  mln_native_window raw{};
  raw.size = sizeof(raw);
  raw.window = window;
  raw.display = display;
  raw.texture = texture.value_or(0);
  raw.canvas = static_cast<mln_web_object>(canvas.value_or(WebObject{}));
  return raw;
}

inline NativeWindow NativeWindow::from_c(const mln_native_window& raw) {
  return {
    .window = raw.window,
    .display = raw.display,
    .texture = detail::nonzero<std::uint32_t>(raw.texture),
    .canvas = detail::nonzero<WebObject>(raw.canvas),
  };
}

inline mln_frame_images FrameImages::to_c() const {
  mln_frame_images raw{};
  raw.size = sizeof(raw);
  raw.color = static_cast<mln_image_id>(color);
  raw.depth = static_cast<mln_image_id>(depth.value_or(ImageId{}));
  return raw;
}

inline FrameImages FrameImages::from_c(const mln_frame_images& raw) {
  return {
    .color = static_cast<ImageId>(raw.color),
    .depth = detail::nonzero<ImageId>(raw.depth),
  };
}

inline FrameImages Frame::get_images() const {
  mln_frame_images out{};
  out.size = sizeof(out);
  detail::call(mln_frame_get_images, handle(), &out);
  return FrameImages::from_c(out);
}

inline void Frame::present(std::uint32_t times) {
  detail::call(mln_frame_present, handle(), times);
  handle_.release();
}

inline void Frame::discard() {
  detail::call(mln_frame_discard, handle());
  handle_.release();
}

inline void Frame::teardown(mln_frame handle) noexcept {
  static_cast<void>(mln_frame_discard(handle, nullptr));
}

/// Log messages from the library.
namespace logging {

/// Sends log messages to a handler.
///
/// Errors:
/// - `Errc::invalid_argument` when `LogHandler::platform_severities` names
///   unknown bits.
/// - `Errc::invalid_state` when `handler`'s queue was released.
///
/// C: `mln_log_set_callback`
inline void set_callback(const LogHandler& handler) {
  Arena arena;
  const mln_log_handler raw_handler = handler.to_c(arena);
  detail::call(mln_log_set_callback, &raw_handler);
  arena.commit();
}

/// Stops logging; `logging::reset()` is this one, and `runtime::reset()`
/// another.
///
/// C: `mln_logging_reset`
inline void reset() { detail::call(mln_logging_reset); }

}  // namespace logging

/// Runtimes.
namespace runtime {

/// Resets every runtime, unlike `logging::reset()`; see `runtime::reset()`.
///
/// C: `mln_runtime_reset`
inline void reset() { detail::call(mln_runtime_reset); }

}  // namespace runtime

/// Values of every shape.
namespace values {

/// The most maps at once.
///
/// C: `mln_values_max_maps`
[[nodiscard]] inline std::uint32_t max_maps() { return mln_values_max_maps(); }

}  // namespace values

}  // namespace mln

#endif  // MAPLIBRE_NATIVE_HPP
