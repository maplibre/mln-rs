// binding-gen's fixture binding: the Kotlin emitter's snapshot of the shapes that the C API's
// surface lacks, compiled with the binding's runtime against the fixture's headers, for the JVM
// and Kotlin/Native. It links nothing: the fixture's exports run in tools/binding-gen/fixture's
// tests.
plugins {
    id("org.maplibre.mln.binding")
}

val repositoryDir = layout.projectDirectory.dir("../../..")
val snapshot = repositoryDir.dir("tools/binding-gen/tests/fixtures/surface/kotlin")

// The snapshot's cinterop definition, over the fixture's headers in place of the C library's.
val fixtureDefinition =
    tasks.register<Copy>("fixtureDefinition") {
        from(snapshot.file("nativeInterop/maplibre_native.def"))
        into(layout.buildDirectory.dir("nativeInterop"))
        filter { line ->
            when {
                line.startsWith("headers =") -> "headers = interop.h"
                line.startsWith("headerFilter =") -> "headerFilter = interop.h maplibre_native_c/*"
                else -> line
            }
        }
    }

mapLibreBinding {
    generated.set(snapshot)
    header.set(layout.projectDirectory.file("include/interop.h"))
    definition.set(fixtureDefinition.map { layout.buildDirectory.file("nativeInterop/maplibre_native.def").get() })
    includeDirs.from(
        layout.projectDirectory.dir("include"),
        repositoryDir.dir("tools/binding-gen/fixture/include"),
        repositoryDir.dir("tools/binding-gen/tests/fixtures/surface/c/include"),
        repositoryDir.dir("ffi/c/include"),
        repositoryDir.dir("ffi/c/include/maplibre_native_c"),
    )
    runtime.set(layout.projectDirectory.dir("../src"))
}
