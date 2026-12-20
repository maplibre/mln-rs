//! Reference-counted cache of browser `GPUShaderModule` handles keyed by
//! preprocessed WGSL source.
//!
//! Style variants that differ only in vertex-stage defines (`HAS_UNIFORM_u_*`,
//! `PROJECTION_GLOBE`, `TERRAIN`) produce byte-identical preprocessed fragment
//! WGSL. Sharing the compiled module avoids redundant browser
//! `createShaderModule` calls.

use std::rc::Rc;

use mln_gfx::util_hash::HashMap;

struct CachedModule<H> {
    key: Rc<str>,
    handle: Rc<H>,
    refs: usize,
}

/// A counted reference to a cached shader module handle.
pub(crate) struct ShaderModule<H> {
    key: Rc<str>,
    handle: Rc<H>,
}

impl<H> ShaderModule<H> {
    pub(crate) fn handle(&self) -> &H {
        &self.handle
    }
}

/// Reference-counted cache mapping preprocessed WGSL source to a shared shader
/// module handle.
pub(crate) struct ShaderModuleCache<H> {
    modules: HashMap<Rc<str>, CachedModule<H>>,
}

impl<H> Default for ShaderModuleCache<H> {
    fn default() -> Self {
        Self { modules: HashMap::default() }
    }
}

impl<H> ShaderModuleCache<H> {
    /// Returns a reference to the module for `source`, invoking `create` only
    /// on a cache miss, and increments its reference count.
    pub(crate) fn acquire(&mut self, source: &str, create: impl FnOnce(&str) -> H) -> ShaderModule<H> {
        if let Some(entry) = self.modules.get_mut(source) {
            entry.refs += 1;
            return ShaderModule { key: Rc::clone(&entry.key), handle: Rc::clone(&entry.handle) };
        }
        let key: Rc<str> = Rc::from(source);
        let handle = Rc::new(create(&key));
        self.modules
            .insert(Rc::clone(&key), CachedModule { key: Rc::clone(&key), handle: Rc::clone(&handle), refs: 1 });
        ShaderModule { key, handle }
    }

    /// Decrements the reference count for `module`, removing and returning the
    /// underlying handle once no shaders reference it.
    pub(crate) fn release(&mut self, module: ShaderModule<H>) -> Option<H> {
        let ShaderModule { key, handle } = module;
        drop(handle);
        let refs = {
            let entry = self.modules.get_mut(&*key)?;
            entry.refs = entry.refs.saturating_sub(1);
            entry.refs
        };
        if refs == 0 {
            let cached = self.modules.remove(&*key)?;
            return Rc::into_inner(cached.handle);
        }
        None
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.modules.len()
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;

    struct TrackedHandle {
        id: u32,
        dropped: Rc<Cell<usize>>,
    }

    impl Drop for TrackedHandle {
        fn drop(&mut self) {
            self.dropped.set(self.dropped.get() + 1);
        }
    }

    #[test]
    fn identical_wgsl_reuses_module_until_last_release() {
        let mut cache = ShaderModuleCache::default();
        let next_id = Cell::new(1u32);
        let dropped = Rc::new(Cell::new(0));
        let make = |_: &str| {
            let id = next_id.get();
            next_id.set(id + 1);
            TrackedHandle { id, dropped: Rc::clone(&dropped) }
        };

        let vs_a = cache.acquire("@vertex fn main() { /* variant A */ }", make);
        let fs_a = cache.acquire("@fragment fn main() { /* shared */ }", make);
        let vs_b = cache.acquire("@vertex fn main() { /* variant B */ }", make);
        let fs_b = cache.acquire("@fragment fn main() { /* shared */ }", make);

        assert_eq!(next_id.get(), 4, "shared fragment WGSL should create only one module");
        assert_eq!(cache.len(), 3);
        assert_ne!(vs_a.handle().id, vs_b.handle().id);
        assert_eq!(fs_a.handle().id, fs_b.handle().id);
        assert_eq!(dropped.get(), 0);

        // Destroying variant A releases its unique vertex module, while the
        // shared fragment module stays live for variant B.
        let freed_vs_a = cache.release(vs_a);
        assert!(freed_vs_a.is_some());
        drop(freed_vs_a);
        assert_eq!(dropped.get(), 1);
        assert_eq!(cache.len(), 2);

        let freed_fs_a = cache.release(fs_a);
        assert!(freed_fs_a.is_none());
        assert_eq!(dropped.get(), 1);
        assert_eq!(cache.len(), 2);

        // Destroying variant B releases both its vertex module and the shared
        // fragment module.
        let freed_vs_b = cache.release(vs_b);
        assert!(freed_vs_b.is_some());
        drop(freed_vs_b);
        let freed_fs_b = cache.release(fs_b);
        assert!(freed_fs_b.is_some());
        drop(freed_fs_b);
        assert_eq!(dropped.get(), 3);
        assert_eq!(cache.len(), 0);

        // Re-acquiring after full release compiles a fresh module.
        let fs_c = cache.acquire("@fragment fn main() { /* shared */ }", make);
        assert_eq!(fs_c.handle().id, 4);
        assert_eq!(cache.len(), 1);

        // Dropping the cache and remaining handle frees the final module once.
        drop(fs_c);
        drop(cache);
        assert_eq!(dropped.get(), 4);
    }
}
