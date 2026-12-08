package org.maplibre.mln

import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.isActive
import kotlinx.coroutines.test.runTest
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonPrimitive
import kotlin.reflect.KClass
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFailsWith
import kotlin.test.assertFalse
import kotlin.test.assertIs
import kotlin.test.assertTrue

/** A failed call throws the exception of its error's kind, with the library's message. */
class ErrorTest {
    private val kinds: List<Triple<ErrorKind, KClass<*>, KClass<*>>> =
        listOf(
            Triple(ErrorKind.INVALID_ARGUMENT, InvalidArgumentException::class, IllegalArgumentException::class),
            Triple(ErrorKind.INVALID_STATE, InvalidStateException::class, IllegalStateException::class),
            Triple(ErrorKind.WRONG_THREAD, WrongThreadException::class, IllegalStateException::class),
            Triple(ErrorKind.UNSUPPORTED, UnsupportedException::class, UnsupportedOperationException::class),
            Triple(ErrorKind.FAILED, FailedException::class, RuntimeException::class),
            Triple(ErrorKind.CANCELLED, CancelledException::class, RuntimeException::class),
            Triple(ErrorKind.BUSY, BusyException::class, IllegalStateException::class),
            Triple(ErrorKind.TARGET_LOST, TargetLostException::class, RuntimeException::class),
            Triple(ErrorKind.NOT_FOUND, NotFoundException::class, NoSuchElementException::class),
            Triple(ErrorKind.ALREADY_EXISTS, AlreadyExistsException::class, IllegalArgumentException::class),
        )

    @Test
    fun eachKindHasAnExceptionOfTheKotlinExceptionItIs() {
        for ((kind, exception, base) in kinds) {
            val thrown = errorOf(statusOf(kind), "the library's message")
            assertTrue(exception.isInstance(thrown), "$kind")
            assertTrue(base.isInstance(thrown), "$kind")
            assertEquals(kind, assertIs<MapLibreException>(thrown).kind)
            assertEquals("the library's message", thrown.message)
            assertEquals(kind, kindOf(statusOf(kind)))
        }
    }

    @Test
    fun everyKindButAStreamsOverflowIsAStatusInTheTable() {
        assertEquals(ErrorKind.entries - ErrorKind.STREAM_OVERFLOW, kinds.map { it.first })
    }

    @Test
    fun aStreamsOverflowIsAFailureOfItsOwnKind() {
        val overflow: FailedException = StreamOverflowException(1)
        assertEquals(ErrorKind.STREAM_OVERFLOW, overflow.kind)
        assertEquals(statusOf(ErrorKind.FAILED), statusOf(ErrorKind.STREAM_OVERFLOW))
    }

    @Test
    fun aStatusWithoutAMessageHasItsKindsMeaning() {
        assertTrue(errorOf(statusOf(ErrorKind.BUSY), "").message.orEmpty().contains("Another call"))
        assertIs<FailedException>(errorOf(-99, ""))
    }

    @Test
    fun aRefusedCallThrowsItsKindsExceptionWithTheLibrarysMessage() {
        val thrown =
            assertFailsWith<InvalidArgumentException> {
                StyleExpression(JsonArray(listOf(JsonPrimitive("no-such-operator"))))
            }
        assertTrue(thrown.message.orEmpty().contains("no-such-operator"))
    }

    @Test
    fun theLibrarysCancellationIsAnErrorThatLeavesTheCoroutineRunning() =
        runTest {
            val thrown =
                assertFailsWith<CancelledException> {
                    awaitCompletion<Unit> { it.fail(errorOf(statusOf(ErrorKind.CANCELLED), "released")) }
                }
            assertFalse(CancellationException::class.isInstance(thrown))
            assertTrue(currentCoroutineContext().isActive)
        }
}
