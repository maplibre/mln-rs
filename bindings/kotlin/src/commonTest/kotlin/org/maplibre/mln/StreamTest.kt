package org.maplibre.mln

import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.async
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.catch
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.toList
import kotlinx.coroutines.test.runTest
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertIs

/** A stream callback's calls are a cold flow of items, which its registration feeds. */
class StreamTest {
    /** The registrations of a stream, and their revocations, as the library would see them. */
    private class Library {
        val sinks = mutableListOf<StreamSink<Int>>()
        var revoked = 0
        val discarded = mutableListOf<Int>()

        fun stream(
            overflow: StreamOverflow = StreamOverflow.FAIL,
            capacity: Int = 16,
            receiver: Any? = this,
        ): Flow<Int> =
            eventStream(
                capacity = capacity,
                overflow = overflow,
                discard = { discarded += it },
                revocation = Revocation("test.revoke", receiver) { revoked++ },
            ) { sinks += it }
    }

    @Test
    fun callsArriveInOrderAsItems() =
        runTest {
            val library = Library()
            val items = async(start = CoroutineStart.UNDISPATCHED) { library.stream().toList() }
            val sink = library.sinks.single()
            sink.send(1)
            sink.sendAll(listOf(2, 3))
            sink.released()
            assertEquals(listOf(1, 2, 3), items.await())
        }

    @Test
    fun aFullStreamDropsItemsAsItsOverflowSays() =
        runTest {
            val cases =
                listOf(
                    StreamOverflow.DROP_OLDEST to listOf(1, 3, 4),
                    StreamOverflow.DROP_NEWEST to listOf(1, 2, 3),
                )
            for ((overflow, expected) in cases) {
                val library = Library()
                val items = async(start = CoroutineStart.UNDISPATCHED) { library.stream(overflow, capacity = 2).toList() }
                val sink = library.sinks.single()
                // The waiting collector takes the first item, and the stream holds two more.
                for (item in 1..4) sink.send(item)
                sink.released()
                assertEquals(expected, items.await(), "$overflow")
            }
        }

    @Test
    fun aFullStreamThatCantDropItemsEndsWithAnErrorAfterItsItems() =
        runTest {
            val library = Library()
            val items = mutableListOf<Int>()
            val error =
                async(start = CoroutineStart.UNDISPATCHED) {
                    var caught: Throwable? = null
                    library.stream(StreamOverflow.FAIL, capacity = 2).catch { caught = it }.collect { items += it }
                    caught
                }
            val sink = library.sinks.single()
            for (item in 1..4) sink.send(item)
            assertIs<StreamOverflowException>(error.await())
            assertEquals(listOf(1, 2, 3), items)
            assertEquals(listOf(4), library.discarded)
        }

    @Test
    fun aFailedRegistrationEndsTheStreamWithItsError() =
        runTest {
            val library = Library()
            val items = async(start = CoroutineStart.UNDISPATCHED) { runCatching { library.stream().toList() } }
            library.sinks
                .single()
                .completion
                .fail(InvalidStateException("the object is gone"))
            assertIs<InvalidStateException>(items.await().exceptionOrNull())
        }

    @Test
    fun endingTheCollectionRevokesTheRegistrationAndDropsWaitingItems() =
        runTest {
            val library = Library()
            val first = async(start = CoroutineStart.UNDISPATCHED) { library.stream().first() }
            val sink = library.sinks.single()
            sink.sendAll(listOf(1, 2, 3))
            assertEquals(1, first.await())
            assertEquals(1, library.revoked)
            assertEquals(listOf(2, 3), library.discarded.sorted())
            // The library's later calls find the stream closed.
            sink.send(4)
            assertEquals(listOf(2, 3, 4), library.discarded.sorted())
        }

    @Test
    fun endingAReplacedStreamKeepsItsReplacement() =
        runTest {
            val library = Library()
            val replaced = async(start = CoroutineStart.UNDISPATCHED) { runCatching { library.stream().first() } }
            val replacement = async(start = CoroutineStart.UNDISPATCHED) { library.stream().first() }
            val (old, new) = library.sinks
            // The library releases the replaced registration, which ends its stream.
            old.released()
            assertIs<NoSuchElementException>(replaced.await().exceptionOrNull())
            assertEquals(0, library.revoked)
            new.send(1)
            assertEquals(1, replacement.await())
            assertEquals(1, library.revoked)
        }

    @Test
    fun aStreamThatEndsAfterItsReplacementsEndedKeepsTheLatestRegistration() =
        runTest {
            val library = Library()
            val gate = CompletableDeferred<Unit>()
            // The first stream's collector is still busy with an item when its replacement comes.
            val first = async(start = CoroutineStart.UNDISPATCHED) { library.stream().collect { gate.await() } }
            library.sinks[0].send(1)
            val second = async(start = CoroutineStart.UNDISPATCHED) { library.stream().first() }
            library.sinks[0].released()
            library.sinks[1].send(2)
            assertEquals(2, second.await())
            assertEquals(1, library.revoked)
            val third = async(start = CoroutineStart.UNDISPATCHED) { library.stream().first() }
            // The first stream ends only now, after the third registered.
            gate.complete(Unit)
            first.await()
            assertEquals(1, library.revoked)
            library.sinks[2].send(3)
            assertEquals(3, third.await())
            assertEquals(2, library.revoked)
        }
}
