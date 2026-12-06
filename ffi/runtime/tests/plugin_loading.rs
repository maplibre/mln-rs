//! The rules of [`RegistryBuilder::load_plugin`] that hold for every plugin:
//! the builder's states, rollback, and the modules a platform can't load.

#![cfg(not(target_family = "wasm"))]

use core::ffi::c_void;

use mln_ffi_runtime::api::registry::{
    PluginEntryPointModule, PluginLibraryPathModule, PluginModule, PluginWebModule, RegistryBuilder,
};
use mln_ffi_runtime::vocab::{NativePointer, WebObject};
use mln_plugin_c::__private::entry_point_closure_trampoline;
use mln_plugin_c::PluginRegistrar;
use mln_plugin_c::mln_plugin::{
    ExprArg, ExprEvalCx, ExprOverloadDesc, ExprParams, ExprType, ExprValue, ExpressionPlugin,
};
use mln_style::error::{Error, ErrorKind};

/// Loads `register` as an in-process plugin's entry function.
fn load<F>(builder: &RegistryBuilder, register: F) -> Result<(), Error>
where
    F: FnOnce(&mut PluginRegistrar<'_>) -> mln_plugin_c::mln_plugin::Result<()>,
{
    let mut slot = Some(register);
    let entry = NativePointer::new(entry_point_closure_trampoline::<F> as *mut c_void).unwrap();
    builder.load_plugin(PluginModule::EntryPoint(PluginEntryPointModule {
        entry,
        user_data: NativePointer::new((&raw mut slot).cast()),
        config: Vec::new(),
    }))
}

/// An expression function of one number, which returns it.
struct Identity(&'static str);

impl ExpressionPlugin for Identity {
    fn name(&self) -> &str {
        self.0
    }

    fn overloads(&self) -> Vec<ExprOverloadDesc> {
        vec![ExprOverloadDesc::new(ExprParams::Fixed(vec![ExprType::Number]), ExprType::Number)]
    }

    fn evaluate(&self, _overload: usize, args: &[ExprArg<'_>], _cx: &ExprEvalCx<'_>) -> Result<ExprValue, String> {
        match args {
            [ExprArg::Number(x)] => Ok(ExprValue::Number(*x)),
            _ => Err("expected a number".into()),
        }
    }
}

#[test]
fn a_loaded_plugins_registrations_reach_the_registry() {
    let builder = RegistryBuilder::create();
    load(&builder, |registrar| registrar.register_expression(Identity("test:identity")).map(drop)).unwrap();
    let registry = builder.build().unwrap();
    assert!(registry.functions().contains("test:identity"));
}

#[test]
fn a_built_builder_loads_no_plugin() {
    let builder = RegistryBuilder::create();
    builder.build().unwrap();
    let error = load(&builder, |_| Ok(())).unwrap_err();
    assert_eq!(error.kind, ErrorKind::InvalidState, "{error}");
}

#[test]
fn a_running_entry_function_holds_its_builder() {
    let builder = RegistryBuilder::create();
    let mut errors = Vec::new();
    load(&builder, |_| {
        errors.push(load(&builder, |_| Ok(())).unwrap_err());
        errors.push(builder.register_builtins().unwrap_err());
        errors.push(builder.build().map(drop).unwrap_err());
        errors.push(builder.with_builder(|_, _| Ok::<_, Error>(())).unwrap_err());
        Ok(())
    })
    .unwrap();
    for error in errors {
        assert_eq!(error.kind, ErrorKind::InvalidState, "{error}");
    }
    builder.register_builtins().unwrap();
    builder.build().unwrap();
}

#[test]
fn a_collision_leaves_the_builder_as_it_was() {
    let builder = RegistryBuilder::create();
    load(&builder, |registrar| registrar.register_expression(Identity("test:taken")).map(drop)).unwrap();
    let error = load(&builder, |registrar| {
        registrar.register_expression(Identity("test:fresh"))?;
        registrar.register_expression(Identity("test:taken"))?;
        Ok(())
    })
    .unwrap_err();
    assert_eq!(error.kind, ErrorKind::AlreadyExists, "{error}");
    let registry = builder.build().unwrap();
    assert!(registry.functions().contains("test:taken"));
    assert!(!registry.functions().contains("test:fresh"));
}

#[test]
fn modules_that_cant_load_fail_with_their_kind() {
    let missing = std::path::Path::new(&std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("tests/no-such-plugin");
    let library =
        |path: String| PluginModule::LibraryPath(PluginLibraryPathModule { path, symbol: None, config: Vec::new() });
    let cases = [
        (library(String::new()), ErrorKind::InvalidArgument),
        (library(missing.to_str().unwrap().to_owned()), ErrorKind::NotFound),
        (
            PluginModule::WebModule(PluginWebModule { module: WebObject::new(1).unwrap(), config: Vec::new() }),
            ErrorKind::Unsupported,
        ),
    ];
    for (module, kind) in cases {
        let builder = RegistryBuilder::create();
        let error = builder.load_plugin(module.clone()).unwrap_err();
        assert_eq!(error.kind, kind, "{module:?}: {error}");
    }
}
