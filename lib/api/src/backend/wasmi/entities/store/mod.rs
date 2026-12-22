//! Data types, functions and traits for `wasmi`'s `Store` implementation.
use crate::{
    AsStoreRef, BackendStore, StoreRef,
    backend::wasmi::bindings::{
        wasm_extern_delete, wasm_extern_t, wasm_store_delete, wasm_store_new, wasm_store_t,
    },
    engine::{AsEngineRef, Engine, EngineRef},
};
use std::sync::{Arc, Mutex};

mod obj;
pub use obj::*;

/// A WebAssembly `store` in `wasmi`.
pub(crate) struct Store {
    pub(crate) engine: Engine,
    pub(crate) inner: *mut wasm_store_t,
    /// The C API handles created in this store. Each one keeps the C store,
    /// and with it every instance's linear memory, alive, so they are
    /// deleted when this store drops.
    pub(crate) handles: StoreHandles,
}

/// The externs (functions, memories, globals, tables) a [`Store`] owns.
///
/// In `wasmi_c_api_impl` every `wasm_extern_t` holds a reference to its
/// store, and the store is freed only when its last reference is gone. A
/// handle that is never deleted therefore keeps the whole store.
/// `wasm_func_t`, `wasm_memory_t`, `wasm_global_t` and `wasm_table_t` are
/// `#[repr(transparent)]` over `wasm_extern_t`, so one list of
/// `wasm_extern_t` pointers, freed with `wasm_extern_delete`, covers them all.
#[derive(Clone, Default)]
pub(crate) struct StoreHandles(Arc<Mutex<Vec<OwnedExtern>>>);

struct OwnedExtern(*mut wasm_extern_t);

// The pointers are only dereferenced by `wasm_extern_delete`, once, when the
// store drops. A store is moved between threads like any other `Store`.
unsafe impl Send for OwnedExtern {}

impl StoreHandles {
    /// Take ownership of a handle created in this store. A null pointer is
    /// ignored.
    pub(crate) fn adopt(&self, handle: *mut wasm_extern_t) {
        if handle.is_null() {
            return;
        }
        self.0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push(OwnedExtern(handle));
    }

    fn delete_all(&self) {
        let handles = std::mem::take(
            &mut *self
                .0
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner()),
        );
        for OwnedExtern(handle) in handles {
            unsafe { wasm_extern_delete(handle) };
        }
    }
}

impl std::fmt::Debug for Store {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Store")
            .field("engine", &self.engine)
            .finish()
    }
}

impl Store {
    pub(crate) fn new(engine: crate::engine::Engine) -> Self {
        let inner: *mut wasm_store_t = unsafe { wasm_store_new(engine.as_wasmi().inner.engine) };
        Self {
            inner,
            engine,
            handles: StoreHandles::default(),
        }
    }

    pub(crate) fn engine(&self) -> &Engine {
        &self.engine
    }

    pub(crate) fn engine_mut(&mut self) -> &mut Engine {
        &mut self.engine
    }
}

impl Drop for Store {
    fn drop(&mut self) {
        // The handles first: the C store is freed when its last reference
        // is gone, which is after these and `wasm_store_delete` below. An
        // `Instance` that outlives this store keeps it until it drops.
        self.handles.delete_all();
        unsafe { wasm_store_delete(self.inner) }
    }
}

impl AsEngineRef for Store {
    fn as_engine_ref(&self) -> EngineRef<'_> {
        EngineRef::new(&self.engine)
    }
}

impl crate::BackendStore {
    /// Consume [`self`] into [`crate::backend::wasmi::store::Store`].
    pub fn into_wasmi(self) -> crate::backend::wasmi::store::Store {
        match self {
            Self::Wasmi(s) => s,
            _ => panic!("Not a `wasmi` store!"),
        }
    }

    /// Convert a reference to [`self`] into a reference [`crate::backend::wasmi::store::Store`].
    pub fn as_wasmi(&self) -> &crate::backend::wasmi::store::Store {
        match self {
            Self::Wasmi(s) => s,
            _ => panic!("Not a `wasmi` store!"),
        }
    }

    /// Convert a mutable reference to [`self`] into a mutable reference [`crate::backend::wasmi::store::Store`].
    pub fn as_wasmi_mut(&mut self) -> &mut crate::backend::wasmi::store::Store {
        match self {
            Self::Wasmi(s) => s,
            _ => panic!("Not a `wasmi` store!"),
        }
    }

    /// Return true if [`self`] is a store from the `wasmi` runtime.
    pub fn is_wasmi(&self) -> bool {
        matches!(self, Self::Wasmi(_))
    }
}

impl crate::Store {
    /// Consume [`self`] into [`crate::backend::wasmi::store::Store`].
    pub(crate) fn into_wasmi(self) -> crate::backend::wasmi::store::Store {
        self.inner.store.into_wasmi()
    }

    /// Convert a reference to [`self`] into a reference [`crate::backend::wasmi::store::Store`].
    pub(crate) fn as_wasmi(&self) -> &crate::backend::wasmi::store::Store {
        self.inner.store.as_wasmi()
    }

    /// Convert a mutable reference to [`self`] into a mutable reference [`crate::backend::wasmi::store::Store`].
    pub(crate) fn as_wasmi_mut(&mut self) -> &mut crate::backend::wasmi::store::Store {
        self.inner.store.as_wasmi_mut()
    }

    /// Return true if [`self`] is a store from the `wasmi` runtime.
    pub fn is_wasmi(&self) -> bool {
        self.inner.store.is_wasmi()
    }
}
