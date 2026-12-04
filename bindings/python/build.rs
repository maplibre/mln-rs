//! Leaves the interpreter's symbols to the process that loads the module, as
//! macOS's linker needs to be told for an extension module.

fn main() {
    pyo3_build_config::add_extension_module_link_args();
}
