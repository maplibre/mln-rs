// binding-gen's fixture binding: the Kotlin emitter's snapshot of the shapes that the C API's
// surface lacks, compiled with the binding's runtime against the fixture's headers. It links
// nothing: the fixture's exports run in tools/binding-gen/fixture's tests.
plugins {
    id("org.maplibre.mln.binding")
}

val repositoryDir = layout.projectDirectory.dir("../../..")
val snapshot = repositoryDir.dir("tools/binding-gen/tests/fixtures/surface/kotlin")

mapLibreBinding {
    generated.set(snapshot)
    header.set(layout.projectDirectory.file("jextract.h"))
    includeDirs.from(
        layout.projectDirectory,
        repositoryDir.dir("tools/binding-gen/fixture/include"),
        repositoryDir.dir("tools/binding-gen/tests/fixtures/surface/c/include"),
        repositoryDir.dir("ffi/c/include"),
        repositoryDir.dir("ffi/c/include/maplibre_native_c"),
    )
    runtime.set(layout.projectDirectory.dir("../src"))
}
