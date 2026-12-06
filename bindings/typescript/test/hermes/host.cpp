// A desktop host of Hermes, React Native's JavaScript engine, which runs the
// TypeScript binding's suite as React Native runs the package: mln_js, linked
// in, over Node-API over JSI (react-native/cpp/node_api_jsi.h), with
// `globalThis.__mlnNative` set to its exports before the bundle runs.
//
//     mln-hermes-host <bundle> [args...]
//
// The bundle is Hermes bytecode or JavaScript. The host runs it, then its
// event loop: the tasks that the environment posts, as React Native's
// CallInvoker runs them, each followed by the runtime's microtasks, and the
// timers of `setTimeout`. It runs until no task, timer or held thread-safe
// function is left, or the bundle calls `__mlnHost.exit()`, and then tears
// the environment down with the library live, as an app that exits does.
// It exits with `__mlnHost.exitCode`, or 1 after an uncaught exception.
//
// What the suite needs of a host besides: `console`, `gc()`, and in
// `__mlnHost` its arguments, its executable, files, and `spawn`, which runs
// the host on another bundle and returns its exit status and output.

#include <array>
#include <chrono>
#include <condition_variable>
#include <cstdio>
#include <cstdlib>
#include <deque>
#include <fstream>
#include <functional>
#include <iostream>
#include <iterator>
#include <map>
#include <memory>
#include <mutex>
#include <optional>
#include <sstream>
#include <string>
#include <utility>
#include <vector>

#include <fcntl.h>
#include <hermes/hermes.h>
#include <jsi/instrumentation.h>
#include <jsi/jsi.h>
#include <poll.h>
#include <spawn.h>
#include <sys/wait.h>
#include <unistd.h>

#include "node_api_jsi.h"

extern char** environ;

namespace jsi = facebook::jsi;

namespace {

using Clock = std::chrono::steady_clock;

/// The host's event loop: the environment's tasks, from any thread, and the
/// timers, on the runtime's thread.
class Loop final : public mln::napi::Host {
 public:
  void post(std::function<void()> task) override {
    {
      std::scoped_lock lock(mutex_);
      tasks_.push_back(std::move(task));
    }
    posted_.notify_one();
  }

  void hold() override { holds_++; }
  void release() override { holds_--; }

  void uncaught(jsi::Runtime& runtime, const jsi::Value& error) override {
    report(runtime, error);
  }

  void report(jsi::Runtime& runtime, const jsi::Value& error) {
    std::string text;
    try {
      if (error.isObject()) {
        jsi::Value stack =
          error.getObject(runtime).getProperty(runtime, "stack");
        if (stack.isString()) {
          text = stack.getString(runtime).utf8(runtime);
        }
      }
      if (text.empty()) {
        text = error.toString(runtime).utf8(runtime);
      }
    } catch (const std::exception& failure) {
      text = failure.what();
    }
    std::cerr << "Uncaught " << text << '\n';
    failed = true;
  }

  /// Adds a timer that runs `callback` after `delay` milliseconds.
  double setTimer(jsi::Function callback, double delay) {
    double id = ++timerId_;
    auto due =
      Clock::now() +
      std::chrono::duration_cast<Clock::duration>(
        std::chrono::duration<double, std::milli>(delay > 0 ? delay : 0)
      );
    timers_.emplace(std::make_pair(due, id), std::move(callback));
    return id;
  }

  void clearTimer(double id) {
    for (auto it = timers_.begin(); it != timers_.end(); ++it) {
      if (it->first.second == id) {
        timers_.erase(it);
        return;
      }
    }
  }

  /// Runs tasks and timers until none is left, or the bundle exits.
  void run(jsi::Runtime& runtime) {
    drain(runtime);
    while (!exiting && !failed) {
      std::function<void()> task;
      std::optional<jsi::Function> timer;
      {
        std::unique_lock lock(mutex_);
        while (tasks_.empty()) {
          bool timerDue =
            !timers_.empty() && timers_.begin()->first.first <= Clock::now();
          if (timerDue) {
            break;
          }
          if (timers_.empty() && holds_ <= 0) {
            return;
          }
          if (timers_.empty()) {
            posted_.wait(lock);
          } else {
            posted_.wait_until(lock, timers_.begin()->first.first);
          }
        }
        if (!tasks_.empty()) {
          task = std::move(tasks_.front());
          tasks_.pop_front();
        }
      }
      if (!task) {
        auto first = timers_.begin();
        timer.emplace(std::move(first->second));
        timers_.erase(first);
      }
      try {
        if (task) {
          task();
        } else {
          timer->call(runtime);
        }
      } catch (const jsi::JSError& error) {
        report(runtime, error.value());
      }
      if (!exiting) {
        drain(runtime);
      }
    }
  }

  void drain(jsi::Runtime& runtime) {
    try {
      runtime.drainMicrotasks();
    } catch (const jsi::JSError& error) {
      report(runtime, error.value());
    }
  }

  /// Drops what the loop holds of the runtime, before it ends.
  void clear() {
    timers_.clear();
    std::scoped_lock lock(mutex_);
    tasks_.clear();
  }

  bool exiting = false;
  bool failed = false;
  int exitCode = 0;

 private:
  std::mutex mutex_;
  std::condition_variable posted_;
  std::deque<std::function<void()>> tasks_;
  int holds_ = 0;
  double timerId_ = 0;
  std::map<std::pair<Clock::time_point, double>, jsi::Function> timers_;
};

/// A file's bytes, as a buffer that Hermes evaluates.
class FileBuffer final : public jsi::Buffer {
 public:
  explicit FileBuffer(std::string bytes) : bytes_(std::move(bytes)) {}
  size_t size() const override { return bytes_.size(); }
  const uint8_t* data() const override {
    return reinterpret_cast<const uint8_t*>(bytes_.data());
  }

 private:
  std::string bytes_;
};

std::string readFile(const std::string& path) {
  std::ifstream file(path, std::ios::binary);
  if (!file) {
    throw std::runtime_error("can't read " + path);
  }
  return {std::istreambuf_iterator<char>(file), {}};
}

using HostFunction = std::function<
  jsi::Value(jsi::Runtime&, const jsi::Value&, const jsi::Value*, size_t)>;

void define(
  jsi::Runtime& runtime, const jsi::Object& object, const char* name,
  unsigned arity, HostFunction body
) {
  object.setProperty(
    runtime, name,
    jsi::Function::createFromHostFunction(
      runtime, jsi::PropNameID::forAscii(runtime, name), arity, std::move(body)
    )
  );
}

std::string join(jsi::Runtime& runtime, const jsi::Value* args, size_t count) {
  std::string line;
  for (size_t index = 0; index < count; index++) {
    if (index > 0) {
      line += ' ';
    }
    line += args[index].toString(runtime).utf8(runtime);
  }
  return line;
}

/// Runs `argv` with its output piped, and returns its exit status, stdout
/// and stderr.
jsi::Value spawnProcess(
  jsi::Runtime& runtime, const std::vector<std::string>& argv
) {
  std::array<int, 2> out{};
  std::array<int, 2> err{};
  if (pipe(out.data()) != 0 || pipe(err.data()) != 0) {
    throw jsi::JSError(runtime, "spawn: can't make a pipe");
  }
  posix_spawn_file_actions_t actions;
  posix_spawn_file_actions_init(&actions);
  posix_spawn_file_actions_adddup2(&actions, out[1], STDOUT_FILENO);
  posix_spawn_file_actions_adddup2(&actions, err[1], STDERR_FILENO);
  posix_spawn_file_actions_addclose(&actions, out[0]);
  posix_spawn_file_actions_addclose(&actions, err[0]);
  std::vector<char*> args;
  for (const std::string& arg : argv) {
    args.push_back(const_cast<char*>(arg.c_str()));
  }
  args.push_back(nullptr);
  pid_t pid = 0;
  int spawned =
    posix_spawn(&pid, args[0], &actions, nullptr, args.data(), environ);
  posix_spawn_file_actions_destroy(&actions);
  close(out[1]);
  close(err[1]);
  if (spawned != 0) {
    close(out[0]);
    close(err[0]);
    throw jsi::JSError(runtime, "spawn: can't run " + argv[0]);
  }
  std::string stdoutText;
  std::string stderrText;
  std::array<pollfd, 2> fds{
    pollfd{out[0], POLLIN, 0},
    pollfd{err[0], POLLIN, 0},
  };
  int open = 2;
  std::array<char, 4096> chunk{};
  while (open > 0) {
    if (poll(fds.data(), fds.size(), -1) < 0) {
      break;
    }
    for (size_t index = 0; index < fds.size(); index++) {
      if (fds[index].fd < 0 || fds[index].revents == 0) {
        continue;
      }
      ssize_t read = ::read(fds[index].fd, chunk.data(), chunk.size());
      if (read <= 0) {
        close(fds[index].fd);
        fds[index].fd = -1;
        open--;
        continue;
      }
      (index == 0 ? stdoutText : stderrText)
        .append(chunk.data(), static_cast<size_t>(read));
    }
  }
  int status = 0;
  waitpid(pid, &status, 0);
  jsi::Object result(runtime);
  result.setProperty(
    runtime, "code",
    WIFEXITED(status) ? jsi::Value(WEXITSTATUS(status)) : jsi::Value::null()
  );
  result.setProperty(
    runtime, "signal",
    WIFSIGNALED(status) ? jsi::Value(WTERMSIG(status)) : jsi::Value::null()
  );
  result.setProperty(
    runtime, "stdout", jsi::String::createFromUtf8(runtime, stdoutText)
  );
  result.setProperty(
    runtime, "stderr", jsi::String::createFromUtf8(runtime, stderrText)
  );
  return result;
}

/// The globals that the suite needs of its host.
void install(
  jsi::Runtime& runtime, facebook::hermes::HermesRuntime& hermes, Loop& loop,
  const std::string& executable, const std::vector<std::string>& args
) {
  jsi::Object global = runtime.global();

  jsi::Object console(runtime);
  for (const char* name : {"log", "info", "debug"}) {
    define(
      runtime, console, name, 0,
      [](
        jsi::Runtime& rt, const jsi::Value&, const jsi::Value* argv,
        size_t count
      ) {
        std::cout << join(rt, argv, count) << '\n' << std::flush;
        return jsi::Value::undefined();
      }
    );
  }
  for (const char* name : {"warn", "error"}) {
    define(
      runtime, console, name, 0,
      [](
        jsi::Runtime& rt, const jsi::Value&, const jsi::Value* argv,
        size_t count
      ) {
        std::cerr << join(rt, argv, count) << '\n' << std::flush;
        return jsi::Value::undefined();
      }
    );
  }
  global.setProperty(runtime, "console", console);

  define(
    runtime, global, "setTimeout", 2,
    [&loop](
      jsi::Runtime& rt, const jsi::Value&, const jsi::Value* argv, size_t count
    ) {
      if (
        count == 0 || !argv[0].isObject() ||
        !argv[0].getObject(rt).isFunction(rt)
      ) {
        throw jsi::JSError(rt, "setTimeout takes a function");
      }
      double delay = count > 1 && argv[1].isNumber() ? argv[1].getNumber() : 0;
      return jsi::Value(
        loop.setTimer(argv[0].getObject(rt).getFunction(rt), delay)
      );
    }
  );
  define(
    runtime, global, "clearTimeout", 1,
    [&loop](
      jsi::Runtime&, const jsi::Value&, const jsi::Value* argv, size_t count
    ) {
      if (count > 0 && argv[0].isNumber()) {
        loop.clearTimer(argv[0].getNumber());
      }
      return jsi::Value::undefined();
    }
  );
  define(
    runtime, global, "gc", 0,
    [&hermes](jsi::Runtime&, const jsi::Value&, const jsi::Value*, size_t) {
      hermes.instrumentation().collectGarbage("suite");
      return jsi::Value::undefined();
    }
  );

  jsi::Object host(runtime);
  jsi::Array list(runtime, args.size());
  for (size_t index = 0; index < args.size(); index++) {
    list.setValueAtIndex(
      runtime, index, jsi::String::createFromUtf8(runtime, args[index])
    );
  }
  host.setProperty(runtime, "args", list);
  host.setProperty(
    runtime, "executable", jsi::String::createFromUtf8(runtime, executable)
  );
  define(
    runtime, host, "exit", 1,
    [&loop](
      jsi::Runtime&, const jsi::Value&, const jsi::Value* argv, size_t count
    ) {
      loop.exitCode = count > 0 && argv[0].isNumber()
                        ? static_cast<int>(argv[0].getNumber())
                        : 0;
      loop.exiting = true;
      return jsi::Value::undefined();
    }
  );
  define(
    runtime, host, "setExitCode", 1,
    [&loop](
      jsi::Runtime&, const jsi::Value&, const jsi::Value* argv, size_t count
    ) {
      loop.exitCode = count > 0 && argv[0].isNumber()
                        ? static_cast<int>(argv[0].getNumber())
                        : 0;
      return jsi::Value::undefined();
    }
  );
  define(
    runtime, host, "makeDirectory", 0,
    [](jsi::Runtime& rt, const jsi::Value&, const jsi::Value*, size_t) {
      const char* tmp = std::getenv("TMPDIR");
      std::string pattern =
        std::string(tmp != nullptr ? tmp : "/tmp") + "/mln-js-test-XXXXXX";
      std::vector<char> path(pattern.begin(), pattern.end());
      path.push_back('\0');
      if (mkdtemp(path.data()) == nullptr) {
        throw jsi::JSError(rt, "can't make a directory");
      }
      return jsi::Value(jsi::String::createFromUtf8(rt, path.data()));
    }
  );
  define(
    runtime, host, "writeFile", 2,
    [](
      jsi::Runtime& rt, const jsi::Value&, const jsi::Value* argv, size_t count
    ) {
      if (count < 2 || !argv[0].isString() || !argv[1].isString()) {
        throw jsi::JSError(rt, "writeFile takes a path and a text");
      }
      std::ofstream file(argv[0].getString(rt).utf8(rt), std::ios::binary);
      file << argv[1].getString(rt).utf8(rt);
      if (!file) {
        throw jsi::JSError(rt, "can't write the file");
      }
      return jsi::Value::undefined();
    }
  );
  define(
    runtime, host, "spawn", 1,
    [](
      jsi::Runtime& rt, const jsi::Value&, const jsi::Value* argv, size_t count
    ) {
      if (
        count < 1 || !argv[0].isObject() || !argv[0].getObject(rt).isArray(rt)
      ) {
        throw jsi::JSError(rt, "spawn takes an array of arguments");
      }
      jsi::Array array = argv[0].getObject(rt).getArray(rt);
      std::vector<std::string> args;
      for (size_t index = 0; index < array.size(rt); index++) {
        args.push_back(array.getValueAtIndex(rt, index).toString(rt).utf8(rt));
      }
      return spawnProcess(rt, args);
    }
  );
  global.setProperty(runtime, "__mlnHost", host);
}

int run(int argc, char** argv) {
  if (argc < 2) {
    std::cerr << "usage: mln-hermes-host <bundle> [args...]\n";
    return 2;
  }
  std::string bundle = argv[1];
  std::vector<std::string> args(argv + 2, argv + argc);
  auto config = hermes::vm::RuntimeConfig::Builder()
                  .withMicrotaskQueue(true)
                  .withEnableHermesInternal(true)
                  .build();
  std::unique_ptr<facebook::hermes::HermesRuntime> hermes =
    facebook::hermes::makeHermesRuntime(config);
  jsi::Runtime& runtime = *hermes;
  auto loop = std::make_shared<Loop>();
  int code = 0;
  {
    mln::napi::Env env(runtime, loop);
    try {
      install(runtime, *hermes, *loop, argv[0], args);
      runtime.global().setProperty(runtime, "__mlnNative", env.load());
      runtime.evaluateJavaScript(
        std::make_shared<FileBuffer>(readFile(bundle)), bundle
      );
      loop->run(runtime);
    } catch (const jsi::JSError& error) {
      loop->report(runtime, error.value());
    } catch (const std::exception& error) {
      std::cerr << "error: " << error.what() << '\n';
      loop->failed = true;
    }
    code = loop->failed ? 1 : loop->exitCode;
    // An app's exit with the library live: the environment's teardown runs
    // its cleanup hooks and finalizers, and then the runtime ends.
    loop->clear();
    env.teardown();
  }
  hermes.reset();
  return code;
}

}  // namespace

int main(int argc, char** argv) {
  try {
    return run(argc, argv);
  } catch (const std::exception& error) {
    std::cerr << "error: " << error.what() << '\n';
    return 1;
  }
}
