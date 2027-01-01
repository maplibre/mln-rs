//! Runtime creation and ownership of shared map resources.

use std::path::PathBuf;
use std::sync::Arc;

use mln_rpc::api::CreateRuntime;
use mln_style::hash::HashMap;
use parking_lot::Mutex;

use crate::host::error::Error;
use crate::host::handles::{self, HandleKind, HandleTable};
use crate::host::types::mln_runtime;
use crate::{MapId, Runtime, RuntimeOptions};

/// The handles of a runtime's maps, by the runtime layer's IDs, which its
/// events name. A map's entry goes once its release has delivered the map's
/// last events.
pub(crate) type MapHandles = Mutex<HashMap<MapId, u64>>;

pub(crate) struct RuntimeObject {
    pub(crate) runtime: Runtime,
    pub(crate) maps: Arc<MapHandles>,
    pub(crate) keep_alive: crate::host::registry::KeepAlive,
}

static RUNTIMES: HandleTable<RuntimeObject> = HandleTable::new(HandleKind::Runtime);

/// The runtime that `runtime` names.
pub(crate) fn resolve(runtime: mln_runtime) -> Result<Arc<RuntimeObject>, Error> {
    RUNTIMES.get(runtime)
}

fn optional_text(value: Option<String>, name: &str) -> Result<Option<String>, Error> {
    if value.as_ref().is_some_and(|text| text.contains('\0')) {
        return Err(Error::invalid_argument(format!("{name} must not contain embedded NUL")));
    }
    Ok(value.filter(|text| !text.is_empty()))
}

pub(crate) fn create(input: CreateRuntime) -> Result<u64, Error> {
    #[cfg(target_family = "wasm")]
    if input.worker_thread_count.is_some() {
        return Err(Error::new(mln_style::error::ErrorKind::Unsupported, "worker_thread_count is native only"));
    }
    let options = RuntimeOptions {
        asset_path: optional_text(input.asset_path, "asset path")?.map(PathBuf::from),
        cache_path: optional_text(input.cache_path, "cache path")?.map(PathBuf::from),
        user_agent: optional_text(input.user_agent, "user agent")?,
        network_status: None,
        #[cfg(not(target_family = "wasm"))]
        worker_thread_count: input
            .worker_thread_count
            .map(|count| {
                std::num::NonZeroUsize::new(count as usize)
                    .ok_or_else(|| Error::invalid_argument("worker_thread_count must be positive"))
            })
            .transpose()?,
        #[cfg(target_family = "wasm")]
        fetch_preloads: None,
    };
    let registry_handle = input.registry.map_or(handles::NULL, |id| id.0);
    #[cfg(target_family = "wasm")]
    let (registry, keep_alive, web_plan) = if registry_handle == handles::NULL {
        (crate::host::registry::registry(), crate::host::registry::empty_keep_alive(), None)
    } else {
        let entry = crate::host::registry::resolve(registry_handle)?;
        let plan = if entry.has_in_process_plugins {
            crate::web::WebWorkerRegistryPlan::LocalOnly
        } else {
            crate::web::WebWorkerRegistryPlan::ReplaySteps(entry.web_steps.clone_all())
        };
        (Arc::clone(&entry.registry), Arc::clone(&entry.keep_alive), Some(plan))
    };
    #[cfg(not(target_family = "wasm"))]
    let (registry, keep_alive) = if registry_handle == handles::NULL {
        (crate::host::registry::registry(), crate::host::registry::empty_keep_alive())
    } else {
        let entry = crate::host::registry::resolve(registry_handle)?;
        (Arc::clone(&entry.registry), Arc::clone(&entry.keep_alive))
    };
    // Before the runtime's threads can call the host.
    crate::host::process_exit::watch();
    #[cfg(target_family = "wasm")]
    let runtime = match web_plan {
        Some(plan) => Runtime::with_registry_and_web_worker_plan(&options, registry, plan)?,
        None => Runtime::with_registry(&options, registry)?,
    };
    #[cfg(not(target_family = "wasm"))]
    let runtime = Runtime::with_registry(&options, registry)?;
    RUNTIMES.insert(Arc::new(RuntimeObject { runtime, maps: Arc::new(Mutex::new(HashMap::default())), keep_alive }))
}

pub(crate) fn release(
    runtime: mln_runtime,
    complete: impl FnOnce(Result<(), mln_style::error::Error>) + Send + 'static,
) -> Result<(), Error> {
    let object = resolve(runtime)?;
    let keep_alive = Arc::clone(&object.keep_alive);
    let reply = crate::Reply::callback(move |result| {
        drop(keep_alive);
        complete(result);
    });
    object.runtime.release(reply)?;
    let _ = RUNTIMES.remove(runtime);
    Ok(())
}

/// Releases `runtime` without waiting, as `mln_handle_dispose()` does. A
/// runtime that was released or disposed already leaves nothing to do.
pub(crate) fn dispose(runtime: mln_runtime) -> Result<(), Error> {
    if let Some(object) = RUNTIMES.retire(runtime)? {
        object.runtime.dispose()?;
    }
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn create() -> mln_runtime {
        super::create(CreateRuntime::default()).unwrap()
    }

    pub(crate) fn with_registry(registry: u64) -> mln_runtime {
        super::create(CreateRuntime {
            registry: Some(mln_rpc::api::RegistryHandle(registry)),
            ..CreateRuntime::default()
        })
        .unwrap()
    }

    pub(crate) fn release(runtime: mln_runtime) {
        let (tx, rx) = std::sync::mpsc::channel();
        super::release(runtime, move |result| {
            let _ = tx.send(result);
        })
        .unwrap();
        rx.recv().unwrap().unwrap();
    }

    #[cfg(not(target_family = "wasm"))]
    #[test]
    fn worker_count_must_be_positive_when_set() {
        let create =
            |count| super::create(CreateRuntime { worker_thread_count: Some(count), ..CreateRuntime::default() });
        assert!(create(0).is_err());
        release(create(1).unwrap());
    }

    #[test]
    fn network_mode_defaults_to_automatic_and_switches_cleanly() {
        use mln_rpc::api::{NetworkMode, NetworkStatus, Service as _};

        use crate::host::rpc::Application;
        let network_state = || Application::network_state(0, ()).unwrap();
        let state = network_state();
        assert_eq!((state.mode, state.status), (NetworkMode::Automatic, NetworkStatus::Online));

        // A runtime in automatic mode leaves the status online, or as the OS
        // monitor saw it if one of its maps loaded a resource.
        let runtime = create();
        assert!(matches!(network_state().status, NetworkStatus::Online | NetworkStatus::Offline));
        release(runtime);

        for (mode, status) in
            [(NetworkMode::Offline, NetworkStatus::Offline), (NetworkMode::Online, NetworkStatus::Online)]
        {
            Application::set_network_mode(0, mode).unwrap();
            let state = network_state();
            assert_eq!((state.mode, state.status), (mode, status));
        }

        Application::set_network_mode(0, NetworkMode::Automatic).unwrap();
    }
}
