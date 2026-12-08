package org.maplibre.mln

import kotlinx.coroutines.runBlocking
import kotlin.system.exitProcess

/** Runs the program of [exits] that its first argument names, with its second as its cache. */
internal fun main(arguments: Array<String>) {
    runBlocking { exits.getValue(arguments[0])(arguments[1]) }
    exitProcess(0)
}
