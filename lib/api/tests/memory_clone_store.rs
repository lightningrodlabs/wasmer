//! A memory cloned into a second store stays usable after the first store
//! drops. The wasmi backend deletes the C API handles a store created when
//! the store drops, so `Memory::try_clone` must not hand the second store a
//! handle that the first store owns. The sys backend clones only shared
//! memories, so the test runs on wasmi alone.
#![cfg(all(feature = "wasmi", not(feature = "sys")))]

use wasmer::*;

#[test]
fn a_cloned_memory_outlives_its_first_store() {
    let mut first = Store::default();
    let memory = Memory::new(&mut first, MemoryType::new(1, None, false)).expect("memory");
    memory.view(&first).write(0, &[7]).expect("write");
    let clone = memory.try_clone(&first).expect("try_clone");

    let mut second = Store::default();
    let moved = Memory::new_from_existing(&mut second, clone);
    drop(first);

    let mut byte = [0u8];
    moved.view(&second).read(0, &mut byte).expect("read");
    assert_eq!(byte, [7]);
}
