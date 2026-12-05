package org.maplibre.mln

/** Off the web nothing is a web object, which only a browser has. */
public actual interface WebObject

/** The C API's ID of [value], which a call can't take off the web. */
internal fun webObjectId(value: WebObject): UInt = throw UnsupportedException("Only a browser has web objects, which $value would be.")

/** The web object of the C API's ID [id], which the library gives only in a browser. */
internal fun webObjectOf(id: UInt): WebObject =
    throw UnsupportedException("Only a browser has web objects, which the library's $id would be.")
