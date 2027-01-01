//! An optional SVG sprite module for native and browser hosts.

fn register(registrar: &mut mln_plugin_guest::PluginRegistrar<'_>) -> mln_plugin::Result<()> {
    mln_vector_sprites::register(registrar)
}

mln_plugin_guest::export_plugin!(register);
