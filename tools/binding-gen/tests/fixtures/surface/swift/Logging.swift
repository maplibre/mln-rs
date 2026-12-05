// MapLibre Native for Swift: the binding of mln-rs's C API.
//
// Generated from mln-rs's binding model by `binding-gen emit swift`; don't
// edit it.

internal import CMapLibreNative

/// The most messages that wait for a `LogCallback`.
public let maxQueuedMessages: UInt32 = 1024

/// The severity of a log message.
///
/// A newer library can give values that this binding doesn't name.
public struct LogSeverity: RawRepresentable, Hashable, Sendable {
  public var rawValue: UInt32

  public init(rawValue: UInt32) {
    self.rawValue = rawValue
  }

  public static let info = LogSeverity(rawValue: 1)

  public static let warning = LogSeverity(rawValue: 2)

  public static let error = LogSeverity(rawValue: 3)
}

/// A set of ``LogSeverity`` values.
public struct LogSeverities: OptionSet, Hashable, Sendable {
  public let rawValue: UInt32

  public init(rawValue: UInt32) {
    self.rawValue = rawValue
  }

  public static let info = LogSeverities(rawValue: 1 << 1)

  public static let warning = LogSeverities(rawValue: 1 << 2)

  public static let error = LogSeverities(rawValue: 1 << 3)

  /// The severities that ``Logging/messages(platformSeverities:)`` logs on a background thread.
  public static let `default`: LogSeverities = [.info, .warning]

  public static let all: LogSeverities = [.info, .warning, .error]
}

/// A log message, as a `LogCallback`'s stream yields it.
public struct LogMessage: Hashable, Sendable {
  /// How severe the message is.
  public var severity: LogSeverity
  /// The code of the event that the message reports, if it has one.
  public var code: Int64?
  public var message: String

  /// The log message of these values.
  public init(severity: LogSeverity, code: Int64? = nil, message: String) {
    self.severity = severity
    self.code = code
    self.message = message
  }
}

extension Runtime {
  /// Sets the least severity that the runtime's maps log.
  public func setLogSeverity(_ severity: LogSeverity) throws(MapLibreError) {
    try call {
      mln_runtime_set_log_severity(handle.raw, mln_log_severity(rawValue: severity.rawValue), $0)
    }
  }
}

/// Log messages from the library.
public enum Logging {
  /// Sends log messages to a handler.
  ///
  /// Returns an ``EventStream`` of the callback's calls, which ends when the library stops sending
  /// them, as when another call takes its place. At most 1024 items wait: a full stream drops the
  /// oldest, and counts it in ``EventStream/dropped``.
  ///
  /// Finishing the stream, or dropping it, calls ``Logging/reset()`` unless the library stopped
  /// sending first.
  ///
  /// - Parameter platformSeverities: The severities that also go to the platform's log; none sends
  ///   ``LogSeverities/all`` nowhere else.
  ///
  /// - Throws: ``MapLibreError`` of kind:
  ///   - ``MapLibreError/Kind/invalidArgument`` when `platformSeverities` names unknown bits.
  public static func messages(
    platformSeverities: LogSeverities
  ) throws(MapLibreError) -> EventStream<LogMessage> {
    let arena = Arena()
    defer { arena.end() }
    let stream = EventStream<LogMessage>(capacity: 1024, overflow: .dropOldest)
    var registration = mln_log_handler()
    registration.size = cSize(of: mln_log_handler.self)
    registration.callback = { userData, severity, code, message in
      StreamSink<LogMessage>.send(userData) {
        try LogMessage(
          severity: LogSeverity(rawValue: severity.rawValue),
          code: pointee(code) { $0 },
          message: string(from: message)
        )
      }
    }
    registration.user_data = arena.adopt(StreamSink(stream))
    registration.release_user_data = releaseUserData
    registration.platform_severities = platformSeverities.rawValue
    let registered = try Registrations.register(revocable: .init("mln_logging_reset")) {
      try call {
        mln_log_set_callback(UnsafePointer(arena.pointer(registration)), $0)
      }
    }
    arena.commit()
    return stream.revoked(as: registered) {
      callIgnoringFailure { mln_logging_reset($0) }
    }
  }

  /// Stops logging; ``Logging/reset()`` is this one, and ``Runtime/reset()`` another.
  public static func reset() {
    callInfallible("mln_logging_reset") {
      mln_logging_reset($0)
    }
  }
}
