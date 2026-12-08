// Errors: a failing call throws `mln::Error`, whose code says its kind.

#include <string>
#include <system_error>
#include <vector>

#include "testing.hpp"

namespace {

/// The error that `call` throws.
template <class Call>
mln::Error thrown(Call call) {
  try {
    call();
  } catch (const mln::Error& error) {
    return error;
  }
  FAIL("the call succeeded");
  return {mln::Errc::failed, ""};
}

}  // namespace

TEST_CASE("a failing call throws its error and the library's message") {
  const mln::Error error =
    thrown([] { mln::StyleExpression(R"(["no-such-operator"])"); });
  CHECK(error.errc() == mln::Errc::invalid_argument);
  CHECK(error.message().find("no-such-operator") != std::string::npos);
  CHECK(thrown([] {
          mln::StyleExpression("{");
        }).errc() == mln::Errc::invalid_argument);

  // An input that the inputs leave unset has no bit.
  const mln::StyleExpression zoom(R"(["zoom"])");
  const mln::Error unset = thrown([&] { static_cast<void>(zoom.evaluate()); });
  CHECK(unset.errc() == mln::Errc::invalid_argument);
  CHECK_FALSE(unset.message().empty());
}

TEST_CASE("an error's code matches its category and the standard's code") {
  struct Case {
    mln::Errc code;
    mln::ErrorCategory category;
    std::errc standard;
  };
  const std::vector<Case> cases = {
    {mln::Errc::invalid_argument, mln::ErrorCategory::argument,
     std::errc::invalid_argument},
    {mln::Errc::already_exists, mln::ErrorCategory::argument,
     std::errc::invalid_argument},
    {mln::Errc::invalid_state, mln::ErrorCategory::state,
     std::errc::not_supported},
    {mln::Errc::wrong_thread, mln::ErrorCategory::state,
     std::errc::not_supported},
    {mln::Errc::busy, mln::ErrorCategory::state, std::errc::not_supported},
    {mln::Errc::not_found, mln::ErrorCategory::lookup,
     std::errc::not_supported},
    {mln::Errc::unsupported, mln::ErrorCategory::unsupported,
     std::errc::not_supported},
    {mln::Errc::cancelled, mln::ErrorCategory::cancelled,
     std::errc::operation_canceled},
  };
  for (const Case& each : cases) {
    const mln::Error error(each.code, "message");
    CAPTURE(error.code().message());
    CHECK(error.errc() == each.code);
    CHECK(error.code() == each.code);
    CHECK(error.code() == each.category);
    CHECK(error.code() == each.standard);
    CHECK(std::string(error.code().category().name()) == "mln");
    CHECK_FALSE(error.code().message().empty());
  }
  // A failure is no other kind's, and matches no standard code.
  const mln::Error failed(mln::Errc::failed, "message");
  CHECK(failed.code() == mln::ErrorCategory::failure);
  CHECK(failed.code() != mln::ErrorCategory::argument);
  CHECK(failed.code() != std::errc::invalid_argument);
  CHECK(
    mln::Error(mln::Errc::target_lost, "").code() == mln::ErrorCategory::failure
  );
  CHECK(
    std::error_condition(mln::ErrorCategory::lookup).message() ==
    "Nothing has the given name or ID."
  );
}

TEST_CASE("each kind of failure throws its code") {
  SUBCASE("a call on an object that its teardown ended") {
    mln::Runtime runtime;
    runtime.dispose();
    testing::Awaited<void> released;
    CHECK(thrown([&] {
            runtime.release(released.completion());
          }).errc() == mln::Errc::invalid_state);
  }
  SUBCASE("a name that something has already") {
    const mln::RegistryBuilder builder;
    const mln::PluginSourceTypeOptions options{
      .name = "test.cpp-source",
      .kind = mln::PluginSourceKindOptions::Raster{},
    };
    builder.register_source_type(options, {.callback = [](auto&&...) {}});
    CHECK(thrown([&] {
            builder.register_source_type(options, {.callback = [](auto&&...) {
                                         }});
          }).errc() == mln::Errc::already_exists);
  }
  SUBCASE("a completion receives the error of its work") {
    const mln::Runtime runtime;
    const mln::Map map =
      testing::styled_map(runtime, testing::red_style, mln::MapMode::static_);
    testing::Awaited<mln::MapUpdate> removed;
    map.remove_style_layer("no-such-layer", removed.completion());
    const mln::Result<mln::MapUpdate> result = removed.wait();
    REQUIRE(result.error() != nullptr);
    CHECK(result.error()->errc() == mln::Errc::not_found);
    CHECK_FALSE(result.has_value());
    CHECK_THROWS_AS(static_cast<void>(result.value()), mln::Error);
  }
}
