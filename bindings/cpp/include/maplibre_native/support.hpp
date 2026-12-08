/// @file
/// The handwritten part of the C++ binding: errors, the delivery queues,
/// completions and wakes that carry a host's callbacks through the C API, the
/// arena of a call's C values, and the views of the values that the library
/// lends. The generated binding, `maplibre_native.hpp`, includes it, with the
/// generated errors, `maplibre_native/errors.hpp`.

#ifndef MAPLIBRE_NATIVE_SUPPORT_HPP
#define MAPLIBRE_NATIVE_SUPPORT_HPP

#include <algorithm>
#include <array>
#include <concepts>
#include <cstddef>
#include <cstdint>
#include <cstring>
#include <functional>
#include <initializer_list>
#include <iterator>
#include <memory>
#include <optional>
#include <span>
#include <stdexcept>
#include <string>
#include <string_view>
#include <system_error>
#include <type_traits>
#include <utility>
#include <variant>
#include <vector>

#include <maplibre_native_c/base.h>
#include <maplibre_native_c/completion.h>
#include <maplibre_native_c/delivery.h>
#include <maplibre_native_c/wake.h>
#include <maplibre_native_c/web.h>

#include "maplibre_native/errors.hpp"

namespace mln {

/// The error of a call or of a completion: its code, one for each failing
/// `mln_status`, and the library's message.
///
/// `code()` compares equal to its `Errc`, to the `ErrorCategory` of its kind
/// and, where the standard library has one that means the same, to a
/// `std::errc`. `what()` is the message followed by the code's description.
class Error : public std::system_error {
 public:
  Error(Errc code, const std::string& message)
      : std::system_error(make_error_code(code), message),
        message_(std::make_shared<const std::string>(message)) {}

  /// The error's code.
  [[nodiscard]] Errc errc() const noexcept {
    return static_cast<Errc>(code().value());
  }

  /// The library's message.
  [[nodiscard]] const std::string& message() const noexcept {
    return *message_;
  }

 private:
  // Shared, so that copying the error doesn't throw.
  std::shared_ptr<const std::string> message_;
};

/// Fails unless the library has the API epoch of the headers that this
/// binding was built with: headers and a library of different epochs aren't
/// compatible.
///
/// Errors:
/// - `Errc::unsupported` when the epochs differ.
inline void check_version() {
  if (mln_c_version() != MLN_C_VERSION) {
    throw Error(Errc::unsupported, "the library has another API epoch");
  }
}

/// Selects the constructor of an object that takes over a handle of the C
/// API, which the object then tears down.
struct Adopt {
  explicit Adopt() = default;
};

/// The tag of an object's constructor that takes over a C handle.
inline constexpr Adopt adopt{};

/// A handle to a JavaScript object of a browser's, which only the browser
/// build of the library takes.
enum class WebObject : mln_web_object {};

/// Tells the host that work is ready for it, such as a delivery queue that
/// has calls to dispatch. An empty wake is off.
///
/// Threads:
/// Runs on any thread, including the host's own during a library call.
/// Return quickly and don't block: set an event that the host's loop waits
/// for, for example.
using Wake = std::function<void()>;

namespace detail {

/// The text of `raw`, which lives as long as the library says it does.
inline std::string_view text(mln_buffer_view raw) noexcept {
  if (raw.data == nullptr) return {};
  return {static_cast<const char*>(raw.data), raw.size};
}

/// The text of `raw`, or none for empty text.
inline std::optional<std::string_view> optional_text(mln_buffer_view raw) {
  const std::string_view value = text(raw);
  if (value.empty()) return std::nullopt;
  return value;
}

/// A copy of the text of `raw`, or none for empty text.
inline std::optional<std::string> optional_string(mln_buffer_view raw) {
  const std::string_view value = text(raw);
  if (value.empty()) return std::nullopt;
  return std::string(value);
}

/// A view of `text`, which the library reads only during the call.
inline mln_buffer_view view(std::string_view text) noexcept {
  return {text.data(), text.size()};
}

/// A view of `text`, empty for none.
template <class Text>
mln_buffer_view view(const std::optional<Text>& text) noexcept {
  if (!text) return {};
  return view(std::string_view(*text));
}

/// The bytes at `raw`, `size` of them.
inline std::span<const std::uint8_t> bytes(
  const std::uint8_t* raw, std::size_t size
) noexcept {
  if (size == 0) return {};
  return {raw, size};
}

/// `raw` as a `T`, or none for zero, which a C value that holds none gives:
/// the null handle, pointer or ID.
template <class T, class Raw>
std::optional<T> nonzero(Raw raw) {
  if (raw == Raw{}) return std::nullopt;
  return static_cast<T>(raw);
}

/// The library's message in `diagnostic`.
inline std::string message(const mln_diagnostic& diagnostic) {
  const auto* end = std::ranges::find(diagnostic.message, '\0');
  return {std::begin(diagnostic.message), end};
}

/// Throws the error of a failing `status` with `message`.
[[noreturn]] inline void fail(mln_status status, const std::string& message) {
  throw Error(errc_of(status), message);
}

/// Throws the error of `status` and `diagnostic`'s message, unless the
/// status is `MLN_STATUS_OK`.
inline void check(mln_status status, const mln_diagnostic& diagnostic) {
  if (status != MLN_STATUS_OK) fail(status, message(diagnostic));
}

/// Calls the C function `function` with `args` and an out diagnostic, and
/// throws the error of the status that it returns.
template <class Function, class... Args>
void call(Function function, Args... args) {
  mln_diagnostic diagnostic{};
  diagnostic.size = sizeof(diagnostic);
  check(function(args..., &diagnostic), diagnostic);
}

/// Calls the C function `function` with `args`, then a buffer, its
/// capacity, an out length and an out diagnostic, until the buffer holds the
/// whole text that the function writes, and returns the text.
template <class Function, class... Args>
std::string read_text(Function function, Args... args) {
  std::string text(255, '\0');
  while (true) {
    std::size_t length = 0;
    mln_diagnostic diagnostic{};
    diagnostic.size = sizeof(diagnostic);
    check(
      function(args..., text.data(), text.size() + 1, &length, &diagnostic),
      diagnostic
    );
    // The function wrote the text only when it fit with its terminator.
    if (length <= text.size()) {
      text.resize(length);
      return text;
    }
    text.resize(length);
  }
}

/// The base of every user data that this binding gives the C API, which a
/// delivery queue releases whatever its callback when it abandons the call.
class UserData {
 public:
  UserData() = default;
  UserData(const UserData&) = delete;
  UserData& operator=(const UserData&) = delete;
  UserData(UserData&&) = delete;
  UserData& operator=(UserData&&) = delete;
  virtual ~UserData() = default;
};

/// User data that holds a value, such as a callback.
template <class T>
class Box final : public UserData {
 public:
  explicit Box(T value) : value_(std::move(value)) {}

  T& value() noexcept { return value_; }

 private:
  T value_;
};

/// User data that holds `value`, which `release_user_data` destroys.
template <class T>
void* box(T value) {
  UserData* user_data = new Box<T>(std::move(value));
  return user_data;
}

/// The value that `box` put in `user_data`.
template <class T>
T& unbox(void* user_data) noexcept {
  return static_cast<Box<T>*>(static_cast<UserData*>(user_data))->value();
}

/// Destroys user data of `box`'s: the C API calls it after a registration's
/// last call, a delivery queue for the calls that it abandons, and an `Arena`
/// when the call that takes the user data fails.
inline void release_user_data(void* user_data) noexcept {
  delete static_cast<UserData*>(user_data);
}

/// Runs `callback`, a host's code that the library calls, with `args`. A
/// callback must not throw: an exception that leaves it ends the program.
template <class Callback, class... Args>
decltype(auto) invoke(Callback& callback, Args&&... args) noexcept {
  return std::invoke(callback, std::forward<Args>(args)...);
}

/// A handle of the C API, which `Teardown` ends unless it was moved or
/// released.
template <class Handle, void (*Teardown)(Handle) noexcept>
class UniqueHandle {
 public:
  UniqueHandle() = default;
  explicit UniqueHandle(Handle handle) noexcept : handle_(handle) {}
  UniqueHandle(const UniqueHandle&) = delete;
  UniqueHandle& operator=(const UniqueHandle&) = delete;
  UniqueHandle(UniqueHandle&& other) noexcept : handle_(other.release()) {}
  UniqueHandle& operator=(UniqueHandle&& other) noexcept {
    if (this != &other) reset(other.release());
    return *this;
  }
  ~UniqueHandle() { reset(Handle{}); }

  [[nodiscard]] Handle get() const noexcept { return handle_; }

  /// Gives up the handle without ending it.
  Handle release() noexcept { return std::exchange(handle_, Handle{}); }

 private:
  void reset(Handle handle) noexcept {
    const Handle old = std::exchange(handle_, handle);
    if (old != Handle{}) Teardown(old);
  }

  Handle handle_{};
};

/// The C form of a value of type `T` that the library gives: `T::c_type`
/// for the binding's records, unions, flags and objects, the underlying
/// integer of an enum, `mln_buffer_view` for text, and `T` itself
/// otherwise.
template <class T>
struct CForm {
  using type = T;
};

template <class T>
  requires requires { typename T::c_type; }
struct CForm<T> {
  using type = typename T::c_type;
};

template <class T>
  requires std::is_enum_v<T>
struct CForm<T> {
  using type = std::underlying_type_t<T>;
};

template <>
struct CForm<std::string_view> {
  using type = mln_buffer_view;
};

template <>
struct CForm<std::string> {
  using type = mln_buffer_view;
};

/// The value of `raw`, the C form of a `T`.
template <class T>
T from_c(const typename CForm<T>::type& raw) {
  if constexpr (std::is_same_v<T, std::string_view>) {
    return text(raw);
  } else if constexpr (std::is_same_v<T, std::string>) {
    return std::string(text(raw));
  } else if constexpr (std::is_enum_v<T>) {
    return static_cast<T>(raw);
  } else if constexpr (requires { T::from_c(raw); }) {
    return T::from_c(raw);
  } else {
    return raw;
  }
}

/// The value of the C form of a `T` that is `size` bytes at `data`. A C
/// form larger than this binding's, of a newer library's, is read as far as
/// this binding knows it, and a smaller one as zeros beyond its end.
template <class T>
T item_at(const void* data, std::size_t size) {
  using Raw = typename CForm<T>::type;
  Raw raw{};
  std::memcpy(&raw, data, std::min(size, sizeof(Raw)));
  return from_c<T>(raw);
}

/// The values of the C list of `count` items at `items`, `item_size` bytes
/// apart, which a newer library's larger records make more than this
/// binding's size of them.
template <class T, class Raw>
std::vector<T> list(
  const Raw* items, std::size_t count, std::size_t item_size = sizeof(Raw)
) {
  std::vector<T> values;
  values.reserve(count);
  const auto* data = reinterpret_cast<const std::byte*>(items);
  for (std::size_t index = 0; index < count; ++index) {
    values.push_back(item_at<T>(data + (index * item_size), item_size));
  }
  return values;
}

/// The value at `raw`, or none for a null pointer.
template <class T>
std::optional<T> optional_from(const typename CForm<T>::type* raw) {
  if (raw == nullptr) return std::nullopt;
  return from_c<T>(*raw);
}

/// The value that `decode` returns, or none when it throws, as it does for a
/// kind of union that this binding doesn't know.
template <class Decode>
auto try_decode(Decode decode) noexcept -> std::optional<decltype(decode())> {
  try {
    return decode();
  } catch (...) {
    return std::nullopt;
  }
}

/// The handle of `object`, or the null handle for none.
template <class T>
typename T::c_type handle_of(const T* object) noexcept {
  return object == nullptr ? typename T::c_type{} : object->handle();
}

}  // namespace detail

/// The memory and callbacks of the C values of one call's arguments: it
/// frees the memory when it ends, and releases the callbacks' user data
/// unless the call took them, which `commit` records.
///
/// The `to_c` functions of the binding's values take one, for hosts that call
/// the C API themselves.
class Arena {
 public:
  Arena() = default;
  Arena(const Arena&) = delete;
  Arena& operator=(const Arena&) = delete;
  Arena(Arena&&) = delete;
  Arena& operator=(Arena&&) = delete;
  ~Arena() {
    for (void* user_data : user_data_) detail::release_user_data(user_data);
  }

  /// `count` zeroed C values of type `T`, which live as long as the arena;
  /// null for none.
  template <class T>
  T* make(std::size_t count) {
    static_assert(std::is_trivially_copyable_v<T>);
    if (count == 0) return nullptr;
    auto block = std::make_shared<std::vector<T>>(count);
    T* items = block->data();
    blocks_.emplace_back(std::move(block));
    return items;
  }

  /// A copy of `value`, which lives as long as the arena.
  template <class T>
  const T* keep(const T& value) {
    T* item = make<T>(1);
    *item = value;
    return item;
  }

  /// The C values of `items`, each of which `encode` returns, in memory that
  /// lives as long as the arena; null for no items.
  template <class Items, class Encode>
  auto list(const Items& items, Encode encode) {
    using Raw = std::remove_cvref_t<decltype(encode(*std::begin(items)))>;
    Raw* raw = make<Raw>(std::size(items));
    std::size_t index = 0;
    for (const auto& item : items) raw[index++] = encode(item);
    return static_cast<const Raw*>(raw);
  }

  /// User data of `detail::box`'s, which the arena releases unless `commit`
  /// runs first.
  void* hold(void* user_data) {
    user_data_.push_back(user_data);
    return user_data;
  }

  /// Gives the user data that the arena holds to the call that took them.
  void commit() noexcept { user_data_.clear(); }

 private:
  std::vector<std::shared_ptr<void>> blocks_;
  std::vector<void*> user_data_;
};

namespace detail {

/// The C form of `wake`, whose user data `arena` holds: a wake without a
/// callback, which is off, when `wake` is empty.
inline mln_wake wake_to_c(const Wake& wake, Arena& arena) {
  mln_wake raw{};
  if (!wake) return raw;
  raw.callback = [](void* user_data) noexcept {
    invoke(unbox<Wake>(user_data));
  };
  raw.user_data = arena.hold(box(wake));
  raw.release_user_data = release_user_data;
  return raw;
}

}  // namespace detail

/// A queue that holds the library's calls of callbacks until the host
/// dispatches them, on a thread and at a time of its choosing.
///
/// Give a queue to a registration or completion to run its calls in
/// `dispatch`; without one, they run on the library's threads. Calls run in
/// the order that the library queued them. Destroying the queue drops the
/// calls that wait in it, and any that its registrations would add later,
/// whose callbacks never run.
///
/// The queue releases the user data of a registration that it abandons as
/// this binding's own. A C registration that a host makes itself and that
/// names the queue must carry user data that the binding made, such as
/// `to_c`'s.
///
/// C: `mln_delivery_queue`
class DeliveryQueue {
 public:
  /// The C API's handle type.
  using c_type = mln_delivery_queue;

  /// Creates a queue that the host dispatches when it chooses.
  DeliveryQueue() : DeliveryQueue(Wake()) {}

  /// Creates a queue that calls `wake` when it gains calls while empty:
  /// dispatch it after each wake.
  ///
  /// C: `mln_delivery_queue_create`
  explicit DeliveryQueue(const Wake& wake) {
    Arena arena;
    mln_delivery_queue_options options{};
    options.size = sizeof(options);
    options.wake = detail::wake_to_c(wake, arena);
    options.release_abandoned_user_data = detail::release_user_data;
    mln_delivery_queue handle{};
    detail::call(mln_delivery_queue_create, &options, &handle);
    arena.commit();
    handle_ = Handle(handle);
  }

  /// Takes over `handle`, a queue of the C API's, which the object releases.
  DeliveryQueue(Adopt /*tag*/, mln_delivery_queue handle) noexcept
      : handle_(handle) {}

  /// Runs the calls in the queue on this thread.
  ///
  /// Errors:
  /// - `Errc::busy` when another dispatch of the queue is running. That
  ///   dispatch runs the calls instead.
  ///
  /// C: `mln_delivery_queue_dispatch`
  void dispatch() const { detail::call(mln_delivery_queue_dispatch, handle()); }

  /// The C API's handle.
  [[nodiscard]] mln_delivery_queue handle() const noexcept {
    return handle_.get();
  }

  /// Gives up the C API's handle without releasing it.
  [[nodiscard]] mln_delivery_queue into_handle() && noexcept {
    return handle_.release();
  }

 private:
  static void teardown(mln_delivery_queue handle) noexcept {
    mln_delivery_queue_release(handle);
  }

  using Handle = detail::UniqueHandle<mln_delivery_queue, &teardown>;
  Handle handle_;
};

namespace detail {

/// The C handle of `queue`, or the null handle.
inline mln_delivery_queue queue_of(const DeliveryQueue* queue) noexcept {
  return queue == nullptr ? mln_delivery_queue{} : queue->handle();
}

}  // namespace detail

/// A set of flags of the C API's, of type `Bits`: the base of the binding's
/// flag sets, which name their bits and sets.
template <class Derived, class Bits>
class FlagSet {
 public:
  /// The C form of a set.
  using c_type = Bits;

  /// The set of `bits`, which may name bits that this binding doesn't, of a
  /// newer library's.
  static constexpr Derived from_bits(Bits bits) noexcept {
    Derived set;
    static_cast<FlagSet&>(set).bits_ = bits;
    return set;
  }

  /// The set of `raw`, its C form.
  static constexpr Derived from_c(Bits raw) noexcept { return from_bits(raw); }

  /// The set's bits.
  [[nodiscard]] constexpr Bits bits() const noexcept { return bits_; }

  /// The set's C form.
  [[nodiscard]] constexpr Bits to_c() const noexcept { return bits_; }

  /// Whether the set has no bits.
  [[nodiscard]] constexpr bool empty() const noexcept { return bits_ == 0; }

  /// Whether the set has every bit of `other`.
  [[nodiscard]] constexpr bool contains(const Derived& other) const noexcept {
    return (bits_ & other.bits()) == other.bits();
  }

  friend constexpr Derived operator|(const Derived& a, const Derived& b) {
    return from_bits(a.bits() | b.bits());
  }
  friend constexpr Derived operator&(const Derived& a, const Derived& b) {
    return from_bits(a.bits() & b.bits());
  }
  friend constexpr Derived operator^(const Derived& a, const Derived& b) {
    return from_bits(a.bits() ^ b.bits());
  }
  /// The bits of `a` that `b` doesn't have.
  friend constexpr Derived operator-(const Derived& a, const Derived& b) {
    return from_bits(a.bits() & ~b.bits());
  }
  friend constexpr Derived& operator|=(Derived& a, const Derived& b) {
    return a = a | b;
  }
  friend constexpr Derived& operator&=(Derived& a, const Derived& b) {
    return a = a & b;
  }
  friend constexpr bool operator==(const Derived& a, const Derived& b) {
    return a.bits() == b.bits();
  }

 private:
  friend Derived;

  constexpr FlagSet() noexcept = default;
  constexpr explicit FlagSet(Bits bits) noexcept : bits_(bits) {}

  Bits bits_ = 0;
};

/// A value of type `T` or the error of the work that would have made it:
/// what a completion receives.
template <class T>
class Result {
 public:
  /// A result that holds `value`.
  // NOLINTNEXTLINE(*-explicit-constructor)
  Result(T value) : outcome_(std::in_place_index<0>, std::move(value)) {}
  /// A result that holds `error`.
  // NOLINTNEXTLINE(*-explicit-constructor)
  Result(Error error) : outcome_(std::in_place_index<1>, std::move(error)) {}

  /// Whether the result holds a value.
  [[nodiscard]] bool has_value() const noexcept {
    return outcome_.index() == 0;
  }
  explicit operator bool() const noexcept { return has_value(); }

  /// The value. Throws the error when the result holds one.
  T& value() & {
    if (!has_value()) throw Error(std::get<1>(outcome_));
    return std::get<0>(outcome_);
  }
  const T& value() const& {
    if (!has_value()) throw Error(std::get<1>(outcome_));
    return std::get<0>(outcome_);
  }
  T&& value() && {
    if (!has_value()) throw Error(std::get<1>(outcome_));
    return std::get<0>(std::move(outcome_));
  }
  T& operator*() & { return value(); }
  const T& operator*() const& { return value(); }
  T* operator->() { return &value(); }
  const T* operator->() const { return &value(); }

  /// The error, or null when the result holds a value.
  [[nodiscard]] const Error* error() const noexcept {
    return std::get_if<1>(&outcome_);
  }

 private:
  std::variant<T, Error> outcome_;
};

/// The outcome of work that makes no value: success, or its error.
template <>
class Result<void> {
 public:
  /// A result of success.
  Result() = default;
  /// A result that holds `error`.
  // NOLINTNEXTLINE(*-explicit-constructor)
  Result(Error error) : error_(std::move(error)) {}

  /// Whether the work succeeded.
  [[nodiscard]] bool has_value() const noexcept { return !error_; }
  explicit operator bool() const noexcept { return has_value(); }

  /// Throws the error when the work failed.
  void value() const {
    if (error_) throw Error(*error_);
  }

  /// The error, or null when the work succeeded.
  [[nodiscard]] const Error* error() const noexcept {
    return error_ ? &*error_ : nullptr;
  }

 private:
  std::optional<Error> error_;
};

/// A list that the library lends a callback, of values that this binding
/// decodes from their C form as they're read. The items are `item_size`
/// bytes apart, which a newer library's larger records make more than this
/// binding's size of them, and they're valid only until the callback
/// returns. Reading an item that holds a kind of union that this binding
/// doesn't know throws `Errc::failed`.
template <class T>
class Strided {
 public:
  /// Reads the items as their C++ values, one by one.
  class Iterator {
   public:
    using value_type = T;
    using difference_type = std::ptrdiff_t;
    using iterator_concept = std::forward_iterator_tag;

    Iterator() = default;
    Iterator(const Strided* list, std::size_t index) noexcept
        : list_(list), index_(index) {}

    T operator*() const { return (*list_)[index_]; }
    Iterator& operator++() noexcept {
      ++index_;
      return *this;
    }
    Iterator operator++(int) noexcept {
      Iterator before = *this;
      ++index_;
      return before;
    }
    friend bool operator==(const Iterator& a, const Iterator& b) noexcept {
      return a.index_ == b.index_;
    }

   private:
    const Strided* list_ = nullptr;
    std::size_t index_ = 0;
  };

  Strided() = default;
  Strided(const void* items, std::size_t item_size, std::size_t size) noexcept
      : items_(static_cast<const std::byte*>(items)),
        item_size_(item_size),
        size_(size) {}

  /// The list that a C list view, `mln_<item>_list`, describes.
  template <class List>
  static Strided from_list(const List& raw) noexcept {
    return {raw.items, raw.item_size, raw.count};
  }

  [[nodiscard]] std::size_t size() const noexcept { return size_; }
  [[nodiscard]] bool empty() const noexcept { return size_ == 0; }

  /// The item at `index`, which is less than `size()`.
  T operator[](std::size_t index) const {
    return detail::item_at<T>(items_ + (index * item_size_), item_size_);
  }

  /// The item at `index`. Throws `std::out_of_range` past the end.
  [[nodiscard]] T at(std::size_t index) const {
    if (index >= size_) throw std::out_of_range("mln::Strided::at");
    return (*this)[index];
  }

  [[nodiscard]] Iterator begin() const noexcept { return {this, 0}; }
  [[nodiscard]] Iterator end() const noexcept { return {this, size_}; }

  /// A copy of every item.
  [[nodiscard]] std::vector<T> to_vector() const { return {begin(), end()}; }

 private:
  const std::byte* items_ = nullptr;
  std::size_t item_size_ = 0;
  std::size_t size_ = 0;
};

/// At most `Capacity` values of `T`, which a struct of the C API's holds in
/// place of a pointer to them.
template <class T, std::size_t Capacity>
class FixedList {
 public:
  FixedList() = default;

  /// A copy of `items`. Throws `Errc::invalid_argument` when there are more
  /// than `Capacity`.
  // NOLINTNEXTLINE(*-explicit-constructor)
  FixedList(std::span<const T> items) : size_(items.size()) {
    if (items.size() > Capacity) {
      throw Error(Errc::invalid_argument, "the list holds too many items");
    }
    std::copy(items.begin(), items.end(), items_.begin());
  }
  FixedList(std::initializer_list<T> items)
      : FixedList(std::span<const T>(items.begin(), items.size())) {}

  [[nodiscard]] static constexpr std::size_t capacity() noexcept {
    return Capacity;
  }
  [[nodiscard]] std::size_t size() const noexcept { return size_; }
  [[nodiscard]] bool empty() const noexcept { return size_ == 0; }
  const T& operator[](std::size_t index) const noexcept {
    return items_[index];
  }
  [[nodiscard]] const T* begin() const noexcept { return items_.data(); }
  [[nodiscard]] const T* end() const noexcept { return items_.data() + size_; }
  [[nodiscard]] std::span<const T> items() const noexcept {
    return {items_.data(), size_};
  }

  /// The values of the first `count` C values at `raw`. Throws
  /// `Errc::failed` when there are more than `Capacity`, which the library
  /// never gives.
  template <class Raw>
  static FixedList from_c(const Raw* raw, std::size_t count) {
    if (count > Capacity) {
      throw Error(Errc::failed, "the library gave a list past its capacity");
    }
    FixedList list;
    list.size_ = count;
    for (std::size_t index = 0; index < count; ++index) {
      list.items_[index] = detail::from_c<T>(raw[index]);
    }
    return list;
  }

  /// Writes the items to the C array `raw`, each of which `encode` returns,
  /// and returns their count.
  template <class Raw, class Encode>
  std::size_t to_c(Raw* raw, Encode encode) const {
    for (std::size_t index = 0; index < size_; ++index) {
      raw[index] = encode(items_[index]);
    }
    return size_;
  }

  friend bool operator==(const FixedList& a, const FixedList& b) {
    return std::equal(a.begin(), a.end(), b.begin(), b.end());
  }

 private:
  std::array<T, Capacity> items_{};
  std::size_t size_ = 0;
};

/// An object of the C API's that the library or another owner holds, which
/// the host uses without ending it: an object that a callback, an event or a
/// result names, or that the host names in a value.
template <class T>
class Borrowed {
 public:
  /// The C API's handle type.
  using c_type = typename T::c_type;

  /// Borrows `handle`.
  explicit Borrowed(c_type handle) noexcept : object_(adopt, handle) {}
  /// Borrows `object`'s handle.
  // NOLINTNEXTLINE(*-explicit-constructor)
  Borrowed(const T& object) noexcept : Borrowed(object.handle()) {}
  Borrowed(const Borrowed& other) noexcept : Borrowed(other->handle()) {}
  Borrowed(Borrowed&& other) noexcept : Borrowed(other->handle()) {}
  Borrowed& operator=(const Borrowed& other) noexcept {
    // The object holds only its handle, which it never ends here.
    std::construct_at(&object_, adopt, other->handle());
    return *this;
  }
  Borrowed& operator=(Borrowed&& other) noexcept {
    return *this = static_cast<const Borrowed&>(other);
  }
  // The handle stays its owner's, so the object is never destroyed.
  // NOLINTNEXTLINE(modernize-use-equals-default)
  ~Borrowed() {}

  /// The borrowed object of `raw`, its handle.
  static Borrowed from_c(c_type raw) noexcept { return Borrowed(raw); }

  const T& operator*() const noexcept { return object_; }
  const T* operator->() const noexcept { return &object_; }

  friend bool operator==(const Borrowed& a, const Borrowed& b) noexcept {
    return a->handle() == b->handle();
  }

 private:
  union {
    T object_;
  };
};

namespace detail {

/// The handle of `object`, or the null handle for none.
template <class T>
typename T::c_type handle_of(
  const std::optional<Borrowed<T>>& object
) noexcept {
  return object ? (*object)->handle() : typename T::c_type{};
}

}  // namespace detail

/// Receives the result of an asynchronous function: its value, of type `T`,
/// or its error, as a `Result<T>`.
///
/// The function takes the completion only when it succeeds: then the
/// callback runs once, perhaps before the function returns. When the
/// function throws, the callback never runs. Either way, the library
/// destroys the callback once it's done with it. The value is a copy of the
/// library's, which the callback may keep.
///
/// Threads:
/// The callback runs in the dispatch of the queue that the completion names,
/// or without one on a library thread. An exception that leaves it ends the
/// program.
template <class T>
class Completion {
 public:
  using Callback = std::function<void(Result<T>)>;

  /// No completion, which a command takes when the caller doesn't need its
  /// result. A function that needs a completion takes one that drops the
  /// result.
  Completion() = default;

  /// A completion that calls `callback` on a library thread.
  template <class F>
    requires std::constructible_from<Callback, F> &&
             (!std::same_as<std::remove_cvref_t<F>, Completion>)
  // NOLINTNEXTLINE(*-explicit-constructor)
  Completion(F&& callback) : callback_(std::forward<F>(callback)) {}

  /// A completion that calls `callback` in `queue`'s dispatch.
  template <class F>
    requires std::constructible_from<Callback, F>
  Completion(const DeliveryQueue& queue, F&& callback)
      : callback_(std::forward<F>(callback)), queue_(queue.handle()) {}

  /// Whether the completion has a callback.
  explicit operator bool() const noexcept { return bool(callback_); }

  /// Moves the completion into a C completion, whose user data `arena`
  /// holds until the call that takes it commits it.
  mln_completion to_c(Arena& arena) && {
    mln_completion raw{};
    raw.size = sizeof(raw);
    raw.callback = trampoline;
    raw.user_data = arena.hold(detail::box(std::move(callback_)));
    raw.release_user_data = detail::release_user_data;
    raw.queue = queue_;
    return raw;
  }

 private:
  static void trampoline(
    void* user_data, const mln_completion_result* raw
  ) noexcept {
    const auto& callback = detail::unbox<Callback>(user_data);
    if (!callback) return;
    detail::invoke(callback, decode(*raw));
  }

  static Result<T> decode(const mln_completion_result& raw);

  Callback callback_;
  mln_delivery_queue queue_{};
};

namespace detail {

template <class T>
struct IsOptional : std::false_type {};
template <class T>
struct IsOptional<std::optional<T>> : std::true_type {};

template <class T>
struct IsVector : std::false_type {};
template <class T>
struct IsVector<std::vector<T>> : std::true_type {};

/// The value of a completion that succeeded, from its items
/// (`mln_completion_result.value`): the one item or none of an optional,
/// every item of a vector, and otherwise the one item. A result without the
/// value that the function promises fails with `Errc::failed`.
template <class T>
T completion_value(const mln_completion_result& raw) {
  const auto* data = static_cast<const std::byte*>(raw.value);
  const std::size_t size = raw.value_size;
  if constexpr (IsOptional<T>::value) {
    if (raw.value_count == 0) return std::nullopt;
    if (data == nullptr) throw Error(Errc::failed, "the result has no value");
    return item_at<typename T::value_type>(data, size);
  } else if constexpr (IsVector<T>::value) {
    if (raw.value_count != 0 && data == nullptr) {
      throw Error(Errc::failed, "the result has no value");
    }
    return list<typename T::value_type>(data, raw.value_count, size);
  } else {
    if (raw.value_count < 1 || data == nullptr) {
      throw Error(Errc::failed, "the result has no value");
    }
    return item_at<T>(data, size);
  }
}

}  // namespace detail

template <class T>
Result<T> Completion<T>::decode(const mln_completion_result& raw) {
  if (raw.status != MLN_STATUS_OK) {
    return Error(
      detail::errc_of(raw.status), std::string(detail::text(raw.diagnostic))
    );
  }
  if constexpr (std::is_void_v<T>) {
    return {};
  } else {
    try {
      return detail::completion_value<T>(raw);
    } catch (const Error& error) {
      return error;
    }
  }
}

}  // namespace mln

#endif  // MAPLIBRE_NATIVE_SUPPORT_HPP
