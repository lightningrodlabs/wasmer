//! Dropping a `Store` must free what its instances hold.
//!
//! Holochain creates a store and an instance for each zome call and drops
//! both when the call returns. On the wasmi backend every C API handle
//! (`wasm_extern_t`, `wasm_memory_t`, `wasm_func_t`, `wasm_instance_t`) keeps
//! its store alive, and wasmer did not delete the handles of an instance's
//! imports and exports. So each call kept its store, with the instance's
//! linear memory, for the life of the process: about 5.5 MB per zome call
//! in the Presence iOS app, until the process ran out of memory.
//!
//! The test counts live heap bytes with its own global allocator, so it is
//! its own test binary and holds one test only.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::Arc;
use std::sync::atomic::{AtomicIsize, Ordering};

use wasmer::*;

struct CountingAllocator;

static LIVE_BYTES: AtomicIsize = AtomicIsize::new(0);

unsafe impl GlobalAlloc for CountingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let ptr = unsafe { System.alloc(layout) };
        if !ptr.is_null() {
            LIVE_BYTES.fetch_add(layout.size() as isize, Ordering::SeqCst);
        }
        ptr
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        let ptr = unsafe { System.alloc_zeroed(layout) };
        if !ptr.is_null() {
            LIVE_BYTES.fetch_add(layout.size() as isize, Ordering::SeqCst);
        }
        ptr
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) };
        LIVE_BYTES.fetch_sub(layout.size() as isize, Ordering::SeqCst);
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let new_ptr = unsafe { System.realloc(ptr, layout, new_size) };
        if !new_ptr.is_null() {
            LIVE_BYTES.fetch_add(new_size as isize - layout.size() as isize, Ordering::SeqCst);
        }
        new_ptr
    }
}

#[global_allocator]
static ALLOCATOR: CountingAllocator = CountingAllocator;

/// 16 pages: 1 MiB of linear memory for each instance.
const MEMORY_PAGES: u32 = 16;
const MIB: isize = 1024 * 1024;
/// Host function imports per instance. Holochain's coordinator zomes import
/// about 80; each import's closure holds the ribosome and the function name.
const HOST_FUNCTIONS: usize = 40;

struct HostEnv;

/// One zome call the way Holochain makes it: a new store, an instance whose
/// host function imports are closures over shared state, a call through an
/// export that reaches the host, a read of the exported memory, and then
/// everything is dropped.
fn one_call(engine: &Engine, module: &Module, shared: &Arc<Vec<u8>>) {
    let mut store = Store::new(engine.clone());
    let env = FunctionEnv::new(&mut store, HostEnv);
    let mut namespace = Exports::new();
    for i in 0..HOST_FUNCTIONS {
        let name = format!("host_{i}");
        let shared = shared.clone();
        let label = name.clone();
        let host = Function::new_typed_with_env(
            &mut store,
            &env,
            move |_env: FunctionEnvMut<HostEnv>, x: i32| -> i32 {
                let _ = (&shared, &label);
                x + 1
            },
        );
        namespace.insert(name, host);
    }
    let mut imports = Imports::new();
    imports.register_namespace("env", namespace);
    let instance = Instance::new(&mut store, module, &imports).expect("instantiate");
    let run = instance
        .exports
        .get_typed_function::<i32, i32>(&store, "run")
        .expect("export run");
    assert_eq!(run.call(&mut store, 41).expect("call run"), 42);
    let memory = instance
        .exports
        .get_memory("memory")
        .expect("export memory");
    assert_eq!(
        memory.view(&store).data_size(),
        MEMORY_PAGES as u64 * 64 * 1024
    );
}

#[test]
fn dropping_a_store_frees_its_instances() {
    let engine = Engine::default();
    let mut wat = String::from("(module\n");
    for i in 0..HOST_FUNCTIONS {
        wat +=
            &format!("  (import \"env\" \"host_{i}\" (func $host_{i} (param i32) (result i32)))\n");
    }
    wat += &format!(
        r#"  (memory (export "memory") {MEMORY_PAGES})
  (func (export "run") (param i32) (result i32)
    local.get 0
    call $host_0))"#
    );
    let module = Module::new(&Store::new(engine.clone()), wat).expect("compile");
    let shared = Arc::new(vec![0u8; 16]);

    // The first calls may fill caches that stay. Measure after them.
    one_call(&engine, &module, &shared);
    one_call(&engine, &module, &shared);
    let before = LIVE_BYTES.load(Ordering::SeqCst);

    const CALLS: isize = 50;
    for _ in 0..CALLS {
        one_call(&engine, &module, &shared);
    }
    let kept = LIVE_BYTES.load(Ordering::SeqCst) - before;

    // Every host closure is dropped with its store.
    assert_eq!(
        Arc::strong_count(&shared),
        1,
        "host function closures outlived their stores"
    );
    // A leaked store keeps the linear memory of every call (50 MiB here); a
    // leaked closure or export vector keeps hundreds of bytes per call.
    assert!(
        kept < CALLS * 256,
        "{CALLS} calls kept {kept} bytes ({} MiB); each dropped store must free what its instances hold",
        kept / MIB
    );
}
