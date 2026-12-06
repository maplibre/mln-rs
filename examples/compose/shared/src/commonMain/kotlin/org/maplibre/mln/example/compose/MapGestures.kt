package org.maplibre.mln.example.compose

import androidx.compose.runtime.withFrameMillis
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.input.pointer.PointerEvent
import androidx.compose.ui.input.pointer.PointerEventType
import androidx.compose.ui.input.pointer.PointerId
import androidx.compose.ui.input.pointer.PointerInputChange
import androidx.compose.ui.input.pointer.PointerType
import androidx.compose.ui.input.pointer.changedToDownIgnoreConsumed
import androidx.compose.ui.input.pointer.changedToUpIgnoreConsumed
import androidx.compose.ui.input.pointer.isSecondaryPressed
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.input.pointer.positionChanged
import kotlinx.coroutines.Job
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import org.maplibre.mln.GestureDelta
import org.maplibre.mln.GestureDragAction
import org.maplibre.mln.GestureEvent
import org.maplibre.mln.GestureInput
import org.maplibre.mln.GestureNextTick
import org.maplibre.mln.GesturePointer
import org.maplibre.mln.GesturePointerDown
import org.maplibre.mln.GesturePointerFlags
import org.maplibre.mln.GestureRecognizer
import org.maplibre.mln.GestureResult
import org.maplibre.mln.InvalidStateException
import org.maplibre.mln.PointerKind
import org.maplibre.mln.ScreenPoint
import kotlin.time.Duration.Companion.milliseconds
import kotlin.time.DurationUnit
import kotlin.time.TimeSource

/**
 * Feeds the pointer's input to [recognizer], which turns touches, pens and a mouse into the map's
 * camera moves: a drag pans, two fingers pinch, twist and tilt, a double tap zooms in, a two-finger
 * tap zooms out, a right drag rotates, the wheel zooms, and a release glides on. This only
 * translates Compose's pointer events and ticks the recognizer when it asks, and calls [onNotch]
 * where the camera passes a notch, such as north on the bearing.
 */
fun Modifier.mapGestures(
    recognizer: GestureRecognizer?,
    onNotch: () -> Unit,
): Modifier =
    pointerInput(recognizer) {
        recognizer ?: return@pointerInput

        // The recognizer takes points in logical pixels, and Compose gives them in pixels.
        fun point(offset: Offset) = ScreenPoint(offset.x / density.toDouble(), offset.y / density.toDouble())

        // The recognizer's clock, in milliseconds, which only goes forward.
        val start = TimeSource.Monotonic.markNow()
        var clock = 0.0

        fun now(): Double {
            clock = maxOf(clock, start.elapsedNow().toDouble(DurationUnit.MILLISECONDS))
            return clock
        }

        coroutineScope {
            var ticks: Job? = null

            // Answers the result's events, and ticks the recognizer when it asks: every frame
            // while the camera glides or eases, or once at a time, as when a press may become a
            // long press.
            fun follow(result: GestureResult) {
                if (result.events.any { it is GestureEvent.Notch }) onNotch()
                ticks?.cancel()
                ticks =
                    when (result.nextTick) {
                        GestureNextTick.FRAME -> {
                            launch {
                                withFrameMillis {}
                                follow(recognizer.tick(now()))
                            }
                        }

                        GestureNextTick.AT -> {
                            launch {
                                delay((result.nextTickMs - now()).milliseconds)
                                follow(recognizer.tick(now()))
                            }
                        }

                        else -> {
                            null
                        }
                    }
            }

            fun handle(
                input: GestureInput,
                change: PointerInputChange,
                timeMs: Double,
            ) {
                val result = recognizer.handleInput(input, timeMs)
                if (result.handled) change.consume()
                follow(result)
            }

            // The pointers that are down, and where each last was.
            val pressed = mutableMapOf<PointerId, ScreenPoint>()
            try {
                awaitPointerEventScope {
                    while (true) {
                        val event = awaitPointerEvent()
                        // The event's times count on the platform's clock, which the recognizer's
                        // follows from the event's latest: only their spacing matters, which the
                        // recognizer measures a release's speed from.
                        val received = now()
                        val latest = event.changes.maxOf { it.uptimeMillis }

                        fun time(uptimeMillis: Long) = maxOf(clock, received - (latest - uptimeMillis))

                        for ((change, position, uptime) in moves(event)) {
                            pressed[change.id] = point(position)
                            handle(
                                GestureInput.PointerMove(GesturePointer(change.id.value.toUInt(), point(position))),
                                change,
                                time(uptime),
                            )
                        }
                        for (change in event.changes) {
                            val pointer = GesturePointer(change.id.value.toUInt(), point(change.position))
                            when {
                                // A wheel's detent zooms a third of a level, and eases.
                                event.type == PointerEventType.Scroll -> {
                                    val delta =
                                        GestureDelta(
                                            anchor = pointer.position,
                                            discrete = true,
                                            pan = ScreenPoint(0.0, 0.0),
                                            zoom = -change.scrollDelta.y / 3.0,
                                            bearing = 0.0,
                                            pitch = 0.0,
                                        )
                                    handle(GestureInput.Delta(delta), change, time(change.uptimeMillis))
                                }

                                change.changedToDownIgnoreConsumed() -> {
                                    pressed[change.id] = pointer.position
                                    val kind = kind(change.type)
                                    val dragAction =
                                        if (event.buttons.isSecondaryPressed) GestureDragAction.ROTATE else GestureDragAction.PAN
                                    // Touches pinch, and a held second tap zooms.
                                    val flags =
                                        if (kind == PointerKind.TOUCH) {
                                            GesturePointerFlags.ALLOW_PINCH + GesturePointerFlags.ALLOW_TAP_DRAG
                                        } else {
                                            GesturePointerFlags.NONE
                                        }
                                    val down = GesturePointerDown(pointer.id, kind, pointer.position, dragAction, flags)
                                    handle(GestureInput.PointerDown(down), change, time(change.uptimeMillis))
                                }

                                // Compose cancels a gesture, as when a parent takes the pointers,
                                // with releases that are already consumed.
                                change.changedToUpIgnoreConsumed() && change.id in pressed -> {
                                    pressed -= change.id
                                    val input =
                                        if (change.isConsumed) GestureInput.PointerCancel(pointer) else GestureInput.PointerUp(pointer)
                                    handle(input, change, time(change.uptimeMillis))
                                }
                            }
                        }
                    }
                }
            } finally {
                // Compose ends this when the map leaves the screen, but the recognizer lives on, so
                // the pointers that are still down end without a tap or a glide. A recognizer that
                // closed with its map first has nothing to end.
                val now = now()
                try {
                    for ((id, position) in pressed) {
                        recognizer.handleInput(GestureInput.PointerCancel(GesturePointer(id.value.toUInt(), position)), now)
                    }
                } catch (_: InvalidStateException) {
                }
            }
        }
    }

/**
 * The samples that [event] batched for the pressed pointers that moved, in time order across the
 * pointers, so that the recognizer measures a release's speed from each.
 */
private fun moves(event: PointerEvent): List<Triple<PointerInputChange, Offset, Long>> =
    event.changes
        .filter {
            it.pressed &&
                !it.changedToDownIgnoreConsumed() &&
                !it.isConsumed &&
                (it.positionChanged() || it.historical.isNotEmpty())
        }.flatMap { change ->
            change.historical.map { Triple(change, it.position, it.uptimeMillis) } +
                Triple(change, change.position, change.uptimeMillis)
        }.sortedBy { it.third }

private fun kind(type: PointerType): PointerKind =
    when (type) {
        PointerType.Mouse -> PointerKind.MOUSE
        PointerType.Stylus, PointerType.Eraser -> PointerKind.PEN
        else -> PointerKind.TOUCH
    }
