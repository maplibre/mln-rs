//! WebAssembly (`wasm32-unknown-unknown`) JavaScript bridge for standalone
//! `WEB_MODULE` plugins (`maplibre_plugin_abi.h`).

#[cfg(target_family = "wasm")]
mod inner {
    use core::cell::Cell;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU32, Ordering};

    use mln_plugin_abi::{ABI_VERSION, GuestOp, raw};
    use mln_runtime::web::c_bridge;
    use wasm_bindgen::prelude::*;

    use crate::error::Error;
    use crate::log_target;
    use crate::plugin_host::{CommitAction, GuestReply, HandleOwner, active_wasm_instance, dispatch, status_to_error};

    static NEXT_INSTANCE_ID: AtomicU32 = AtomicU32::new(1);

    static BRIDGE: crate::export::WasmSync<Cell<Option<JsValue>>> = crate::export::WasmSync(Cell::new(None));
    /// The commits of the host calls whose replies the bridge is still
    /// writing into their plugins' memory, the latest last.
    static PENDING_COMMITS: crate::export::WasmSync<Cell<Vec<Option<CommitAction>>>> =
        crate::export::WasmSync(Cell::new(Vec::new()));

    pub(crate) fn set_bridge(bridge: JsValue) {
        BRIDGE.0.set((!bridge.is_null() && !bridge.is_undefined()).then_some(bridge));
    }

    #[inline(never)]
    fn get_bridge() -> Result<JsValue, Error> {
        let value = BRIDGE.0.take();
        let cloned = value.clone();
        BRIDGE.0.set(value);
        cloned.ok_or_else(|| {
            crate::error::c_err!(
                InvalidState,
                "WebAssembly plugin bridge is not installed (call mlnWebSetPluginBridge first)"
            )
        })
    }

    #[inline(never)]
    fn check_status(status: raw::Status) -> Result<(), Error> {
        if status == raw::STATUS_OK { Ok(()) } else { Err(status_to_error(status)) }
    }

    pub(crate) fn allocate_instance_id() -> u32 {
        NEXT_INSTANCE_ID.fetch_add(1, Ordering::Relaxed)
    }

    pub(crate) fn ensure_bridge_installed() -> Result<(), Error> {
        let _ = get_bridge()?;
        Ok(())
    }

    /// Calls `bridge.loadModule(instanceId, wasmModule, MLN_PLUGIN_ABI_VERSION, config)`.
    #[inline(never)]
    pub(crate) fn load_module(instance_id: u32, wasm_module: &JsValue, config: &[u8]) -> Result<(), Error> {
        let bridge = get_bridge()?;
        let status = c_bridge::plugin_call(&bridge, instance_id, ABI_VERSION, wasm_module, 0, config, &[])
            .map_err(|_| crate::error::c_err!(Failed, "plugin bridge.loadModule failed"))?;
        check_status(status)
    }

    /// Calls `bridge.invoke(instanceId, opcode, handle, req, payload)`.
    #[inline(never)]
    pub(crate) fn invoke(
        instance_id: u32,
        op: GuestOp,
        handle: u64,
        req: &[u8],
        payload: &[u8],
    ) -> Result<GuestReply, Error> {
        let bridge = get_bridge()?;
        let status = c_bridge::plugin_call(&bridge, instance_id, op.as_u32(), &JsValue::NULL, handle, req, payload)
            .map_err(|_| crate::error::c_err!(Failed, "plugin bridge.invoke failed"))?;
        check_status(status)?;
        let reply =
            c_bridge::take_plugin_bytes(0).map_err(|_| crate::error::c_err!(Failed, "invalid plugin bridge reply"))?;
        let payload = c_bridge::take_plugin_bytes(1)
            .map_err(|_| crate::error::c_err!(Failed, "invalid plugin bridge payload"))?;
        Ok(GuestReply { reply, payload })
    }

    /// Calls `bridge.dropInstance(instanceId)`.
    #[inline(never)]
    pub(crate) fn drop_instance(instance_id: u32) {
        let ok = get_bridge().is_ok_and(|bridge| c_bridge::drop_plugin(&bridge, instance_id));
        if !ok {
            mln_engine::log_warn!(target: log_target::GENERAL, instance_id, "dropInstance failed");
        }
    }

    /// Registry-lifetime teardown guard stored only in `RegistryEntry.keep_alive`
    /// (never retained by `GuestTarget` or `CompiledExpr`), so draining the
    /// instance's host-owned handles runs deterministically when the registry
    /// and all maps/sessions/workers built from it drop — breaking any cycle
    /// where a leaked compiled expression holds `Arc<GuestTarget>` ->
    /// `Arc<WasmInstanceGuard>`.
    pub(crate) struct WasmOwnerTeardownGuard {
        instance_id: u32,
    }

    impl WasmOwnerTeardownGuard {
        pub(crate) fn new(instance_id: u32) -> Arc<Self> {
            Arc::new(Self { instance_id })
        }
    }

    impl Drop for WasmOwnerTeardownGuard {
        fn drop(&mut self) {
            if !crate::process_exit::exiting() {
                crate::plugin_host::drain_owner_handles(HandleOwner::Wasm(self.instance_id));
            }
        }
    }

    /// Owns the lifetime of one instantiated standalone Wasm plugin instance.
    pub(crate) struct WasmInstanceGuard {
        instance_id: u32,
    }

    impl WasmInstanceGuard {
        pub(crate) fn new(instance_id: u32) -> Arc<Self> {
            Arc::new(Self { instance_id })
        }

        pub(crate) fn instance_id(&self) -> u32 {
            self.instance_id
        }
    }

    impl Drop for WasmInstanceGuard {
        fn drop(&mut self) {
            if !crate::process_exit::exiting() {
                crate::plugin_host::drain_owner_handles(HandleOwner::Wasm(self.instance_id));
                drop_instance(self.instance_id);
            }
        }
    }

    /// Entry point invoked by `mlnWebPluginHostCall`.
    ///
    /// What the call registers takes effect only at the
    /// [commit](commit_plugin_host_call) that the bridge makes once it has
    /// written the reply into the plugin's memory, so that a plugin that never
    /// gets its reply keeps what it registered, as with a native host's reply
    /// writer. The bridge commits or abandons each call that returns, in the
    /// order the calls return.
    #[inline(never)]
    pub(crate) fn handle_plugin_host_call(opcode: u32, handle: u64, req: &[u8], payload: &[u8]) -> JsValue {
        crate::logging::install_logger();
        let outcome = mln_engine::exec::panic::catch(|| {
            let guard = active_wasm_instance().ok_or_else(|| {
                crate::error::c_err!(
                    InvalidState,
                    "WebAssembly plugin host call outside an active WebAssembly plugin call"
                )
            })?;
            let owner = HandleOwner::Wasm(guard.instance_id());
            dispatch::handle_host_call(owner, opcode, handle, req, payload)
        });
        let (result, commit) = match outcome {
            Ok(Ok(reply)) => (c_bridge::host_result(raw::STATUS_OK, &reply.reply, &reply.payload, ""), reply.on_commit),
            Ok(Err(err)) => (c_bridge::host_result(err.status(), &[], &[], err.message()), None),
            Err(panic_msg) => {
                let err = crate::export::panicked(&panic_msg);
                (c_bridge::host_result(err.status(), &[], &[], err.message()), None)
            }
        };
        let mut pending = PENDING_COMMITS.0.take();
        pending.push(commit);
        PENDING_COMMITS.0.set(pending);
        result
    }

    /// Entry point invoked by `mlnWebPluginHostCommit`.
    ///
    /// Commits what the latest uncommitted [host call](handle_plugin_host_call)
    /// registered, once the bridge has written its reply into the plugin's
    /// memory, or abandons it, for `commit` false, when the bridge couldn't.
    /// Returns `{status, diagnostic}`: the commit's failure, which the plugin
    /// gets as the call's.
    #[inline(never)]
    pub(crate) fn commit_plugin_host_call(commit: bool) -> JsValue {
        let mut pending = PENDING_COMMITS.0.take();
        let action = pending.pop().flatten();
        PENDING_COMMITS.0.set(pending);
        let outcome = match action {
            Some(action) if commit => mln_engine::exec::panic::catch(action),
            // Dropping the action leaves what the call registered with the
            // plugin.
            _ => Ok(Ok(())),
        };
        match outcome {
            Ok(Ok(())) => c_bridge::host_result(raw::STATUS_OK, &[], &[], ""),
            Ok(Err(err)) => c_bridge::host_result(err.status(), &[], &[], err.message()),
            Err(panic_msg) => {
                let err = crate::export::panicked(&panic_msg);
                c_bridge::host_result(err.status(), &[], &[], err.message())
            }
        }
    }
}

#[cfg(target_family = "wasm")]
pub(crate) use inner::{
    WasmInstanceGuard, WasmOwnerTeardownGuard, allocate_instance_id, commit_plugin_host_call, ensure_bridge_installed,
    handle_plugin_host_call, invoke, load_module, set_bridge,
};
