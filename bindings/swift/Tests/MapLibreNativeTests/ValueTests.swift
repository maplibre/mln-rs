import CMapLibreNative
import Testing

@testable import MapLibreNative

extension MapLibreNativeTests {
  /// Values: the generated conversions, and the errors of calls.
  @Suite struct Values {
    @Test func theLibraryHasTheHeadersEpoch() throws {
      try checkVersion()
    }

    @Test func aStyleExpressionParsesReportsWhatItReadsAndEvaluates() throws {
      let expression = try StyleExpression(expression: #"["*", ["zoom"], 2]"#)
      let info = try expression.getInfo()
      #expect(info.isFeatureConstant)
      #expect(!info.isZoomConstant)
      #expect(try expression.evaluate(inputs: StyleExpressionInputs(zoom: 3)) == "6.0")
    }

    @Test(
      arguments: [
        (#"["no-such-operator"]"#, "no-such-operator"),
        ("{", nil),
      ] as [(String, String?)]
    )
    func aFailingCallThrowsItsKindAndTheLibrarysMessage(expression: String, mentions: String?) {
      let error = #expect(throws: MapLibreError.self) {
        try StyleExpression(expression: expression)
      }
      #expect(error?.kind == .invalidArgument)
      #expect(error?.kind.category == .argument)
      if let mentions {
        #expect(error?.message.contains(mentions) == true)
      }
      #expect(error?.message.isEmpty == false)
    }

    @Test func eachKindHasItsStatusAndCategory() {
      let cases: [(MapLibreError.Kind, mln_status, MapLibreError.Category)] = [
        (.invalidArgument, MLN_STATUS_INVALID_ARGUMENT, .argument),
        (.invalidState, MLN_STATUS_INVALID_STATE, .state),
        (.wrongThread, MLN_STATUS_WRONG_THREAD, .state),
        (.unsupported, MLN_STATUS_UNSUPPORTED, .unsupported),
        (.failed, MLN_STATUS_NATIVE_ERROR, .failure),
        (.cancelled, MLN_STATUS_CANCELLED, .cancelled),
        (.busy, MLN_STATUS_BUSY, .state),
        (.targetLost, MLN_STATUS_TARGET_LOST, .failure),
        (.notFound, MLN_STATUS_NOT_FOUND, .lookup),
        (.alreadyExists, MLN_STATUS_ALREADY_EXISTS, .argument),
      ]
      for (kind, status, category) in cases {
        #expect(kind.status == status)
        #expect(MapLibreError.Kind(status: status) == kind)
        #expect(kind.category == category, "\(kind)")
      }
      #expect(MapLibreError.Kind(status: MLN_STATUS_OK) == nil)
      // A status that the binding doesn't know is a failure.
      #expect(MapLibreError.Kind(status: mln_status(rawValue: -99)) == .failed)
      #expect(MapLibreError.Kind.streamOverflow.category == .failure)
    }

    @Test func anInputThatTheInputsLeaveUnsetHasNoBit() throws {
      let expression = try StyleExpression(expression: #"["zoom"]"#)
      let error = #expect(throws: MapLibreError.self) { try expression.evaluate() }
      #expect(error?.kind == .invalidArgument)
    }

    @Test func anOptionsFieldSetsItsBitOnlyWhenItHoldsAValue() throws {
      let number = StyleExpressionType(kind: .number, itemKind: .value, itemCount: 0)
      let error = #expect(throws: MapLibreError.self) {
        try StyleExpression(
          expression: #""text""#,
          options: StyleExpressionOptions(expectedType: number)
        )
      }
      #expect(error?.kind == .invalidArgument)
      _ = try StyleExpression(expression: #""text""#, options: StyleExpressionOptions())
    }

    @Test func inputsPassTheirTextJSONAndLists() throws {
      let image = try StyleExpression(expression: #"["image", "marker"]"#)
      #expect(try image.evaluate().contains(#""available":false"#))
      let available = try image.evaluate(
        inputs: StyleExpressionInputs(availableImages: ["pin", "marker"])
      )
      #expect(available.contains(#""available":true"#))

      let get = try StyleExpression(expression: #"["get", "name"]"#)
      let feature = #"{"type": "Feature", "properties": {"name": "Zürich"}, "geometry": null}"#
      #expect(try get.evaluate(inputs: StyleExpressionInputs(feature: feature)) == #""Zürich""#)
    }

    @Test func returnedTextLongerThanTheFirstBufferArrivesWhole() throws {
      let quoted = "\"\(String(repeating: "a", count: 1000))\""
      #expect(try StyleExpression(expression: quoted).evaluate() == quoted)
    }

    @Test func flagsHoldABitForEachValueFromTheOffset() {
      #expect(LogSeverities.default.rawValue == 0b0110)
      #expect(LogSeverities.all == [.info, .warning, .error])
      #expect(LogSeverities(rawValue: 0b1000) == .error)
    }

    @Test func enumsKeepValuesThatTheBindingDoesntName() {
      let newer = LogEvent(rawValue: 999)
      #expect(newer.rawValue == 999)
      #expect(newer != .general)
    }

    @Test func anOptionsListSetsItsBitOnlyWhenItHoldsAList() throws {
      let arena = Arena()
      defer { arena.end() }
      #expect(try GestureAxisOptions().encode(arena).fields == 0)
      let notches = [GestureNotch(spacing: 90, offset: 0, kind: 3)]
      let raw = try GestureAxisOptions(notches: notches).encode(arena)
      #expect(raw.fields == MLN_GESTURE_AXIS_OPTION_NOTCHES.rawValue)
      #expect(raw.notch_count == 1)
      #expect(raw.notches?.pointee.kind == 3)
    }

    @Test func aFixedListOfUnionsConvertsEachItemAndFailsOnAKindItDoesntKnow() throws {
      var raw = mln_gesture_result()
      raw.event_count = 2
      withUnsafeMutableBytes(of: &raw.events) { bytes in
        let events = bytes.bindMemory(to: mln_gesture_event.self)
        events[0].kind = MLN_GESTURE_EVENT_KIND_TAP
        events[0].data.tap.id = 3
        events[0].data.tap.position = mln_screen_point(x: 1, y: 2)
        events[1].kind = MLN_GESTURE_EVENT_KIND_NOTCH
        events[1].data.notch.axis = MLN_GESTURE_AXIS_BEARING
        events[1].data.notch.kind = 7
        events[1].data.notch.value = 90
      }
      let result = try GestureResult(decoding: raw)
      #expect(result.events.count == 2)
      guard case .tap(let tap) = result.events[0], case .notch(let notch) = result.events[1] else {
        Issue.record("the events aren't a tap and a notch: \(result.events)")
        return
      }
      #expect(tap.id == 3)
      #expect(tap.position == ScreenPoint(x: 1, y: 2))
      #expect(notch.axis == .bearing)

      let arena = Arena()
      defer { arena.end() }
      let back = try result.encode(arena)
      #expect(back.event_count == 2)
      #expect(try GestureResult(decoding: back) == result)

      withUnsafeMutableBytes(of: &raw.events) { bytes in
        bytes.bindMemory(to: mln_gesture_event.self)[1].kind = mln_gesture_event_kind(rawValue: 99)
      }
      let error = #expect(throws: MapLibreError.self) { try GestureResult(decoding: raw) }
      #expect(error?.kind == .failed)
    }

    @Test func aUnionsVariantConvertsToItsCPayload() throws {
      let arena = Arena()
      defer { arena.end() }
      let response = PluginTileResponse.error(PluginTileError(message: "offline", retrying: true))
      let raw = try response.encode(arena)
      #expect(raw.kind == MLN_PLUGIN_TILE_RESPONSE_KIND_ERROR)
      #expect(string(from: raw.data.error.message) == "offline")
      #expect(raw.data.error.retrying)
    }

    @Test func tooManyItemsForAFixedListFailAsAnInvalidArgument() throws {
      let arena = Arena()
      defer { arena.end() }
      var result = try GestureResult(decoding: mln_gesture_result())
      let tap = GestureEvent.tap(GestureTap(id: 1, position: ScreenPoint(x: 0, y: 0)))
      result.events = Array(repeating: tap, count: 1000)
      let error = #expect(throws: MapLibreError.self) { try result.encode(arena) }
      #expect(error?.kind == .invalidArgument)
    }
  }
}
