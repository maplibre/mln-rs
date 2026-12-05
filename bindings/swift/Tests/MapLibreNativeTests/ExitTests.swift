import Foundation
import Testing

@testable import MapLibreNative

extension MapLibreNativeTests {
  /// The process exits with the library's objects and callbacks live.
  @Suite struct Exit {
    @Test func theProcessExitsWithObjectsAndAStreamNobodyReads() async {
      await #expect(processExitsWith: .success) {
        let messages = try? Logging.messages(platformSeverities: .all)
        let runtimes = (0..<8).compactMap { _ in try? Runtime() }
        withExtendedLifetime((messages, runtimes)) { exit(0) }
      }
    }

    @Test func theProcessExitsWithAConsumerWaitingOnAStream() async {
      await #expect(processExitsWith: .success) {
        guard let messages = try? Logging.messages(platformSeverities: []) else { exit(1) }
        Task {
          var iterator = messages.makeAsyncIterator()
          _ = try? await iterator.next()
        }
        exit(0)
      }
    }

    @Test func theProcessExitsWithWorkLeftUnawaited() async {
      await #expect(processExitsWith: .success) {
        guard let runtime = try? Runtime() else { exit(1) }
        Task { try? await runtime.runCacheDatabaseOperation(operation: .pack) }
        exit(0)
      }
    }

    @Test func theProcessExitsWhileTheLibrarysThreadsLog() async {
      await #expect(processExitsWith: .success) {
        Logging.setAsyncSeverityMask(mask: .all)
        let messages = try? Logging.messages(platformSeverities: [])
        for runtime in (0..<8).compactMap({ _ in try? Runtime() }) {
          try? runtime.dispose()
        }
        withExtendedLifetime(messages) { exit(0) }
      }
    }
  }
}
