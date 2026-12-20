use std::error::Error;

use crate::{
    AsStoreMut,
    wasmi::{bindings::*, vm::VMExceptionRef},
};

/// Prefix of the trap message that carries the address of a user error.
const USER_ERROR_MARKER: &str = "🐛";

/// Reads the user error address out of a trap message that `into_wasm_trap`
/// built. `wasm_trap_message` returns the `Debug` form of the wasmi error,
/// `Error { kind: Message("🐛0x7f…") }`. Only that exact form is accepted, so
/// a message with other text around the marker is never read as an address.
fn user_error_address(message: &str) -> Option<usize> {
    let hex = message
        .strip_prefix("Error { kind: Message(\"")?
        .strip_suffix("\") }")?
        .strip_prefix(USER_ERROR_MARKER)?
        .strip_prefix("0x")?;
    if hex.is_empty() || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    usize::from_str_radix(hex, 16).ok()
}

/// The message of a wasm-c-api trap, as `wasm_trap_message` returns it.
fn trap_message(trap: *const wasm_trap_t) -> String {
    let mut vec: wasm_byte_vec_t = Default::default();
    unsafe {
        wasm_byte_vec_new_empty(&mut vec);
        wasm_trap_message(trap, &mut vec);
    }
    let message = if vec.data.is_null() || vec.size == 0 {
        String::new()
    } else {
        // `wasm_trap_message` ends the message with a NUL byte.
        let bytes = unsafe { std::slice::from_raw_parts(vec.data as *const u8, vec.size) };
        let bytes = bytes.strip_suffix(&[0]).unwrap_or(bytes);
        String::from_utf8_lossy(bytes).into_owned()
    };
    unsafe { wasm_byte_vec_delete(&mut vec) };
    message
}

#[derive(Debug)]
enum InnerTrap {
    User(Box<dyn Error + Send + Sync>),
    CApi(*mut wasm_trap_t),
}

/// A struct representing a Trap
pub struct Trap {
    inner: InnerTrap,
}

unsafe impl Send for Trap {}
unsafe impl Sync for Trap {}

impl Trap {
    pub fn user(error: Box<dyn Error + Send + Sync>) -> Self {
        Self {
            inner: InnerTrap::User(error),
        }
    }

    /// Attempts to downcast the `Trap` to a concrete type.
    pub fn downcast<T: Error + 'static>(self) -> Result<T, Self> {
        match self.inner {
            // We only try to downcast user errors
            InnerTrap::User(err) if err.is::<T>() => Ok(*err.downcast::<T>().unwrap()),
            _ => Err(self),
        }
    }

    /// Attempts to downcast the `Trap` to a concrete type.
    pub fn downcast_ref<T: Error + 'static>(&self) -> Option<&T> {
        match &self.inner {
            // We only try to downcast user errors
            InnerTrap::User(err) if err.is::<T>() => err.downcast_ref::<T>(),
            _ => None,
        }
    }

    /// Returns true if the `Trap` is the same as T
    pub fn is<T: Error + 'static>(&self) -> bool {
        match &self.inner {
            InnerTrap::User(err) => err.is::<T>(),
            _ => false,
        }
    }

    /// Returns true if the `Trap` is an exception
    pub fn is_exception(&self) -> bool {
        false
    }

    /// If the `Trap` is an uncaught exception, returns it.
    pub fn to_exception_ref(&self) -> Option<VMExceptionRef> {
        None
    }

    pub unsafe fn into_wasm_trap(self, store: &mut impl AsStoreMut) -> *mut wasm_trap_t {
        match self.inner {
            InnerTrap::CApi(t) => t,
            InnerTrap::User(err) => {
                let err_ptr = Box::into_raw(Box::new(err));
                let mut data = unsafe { std::mem::zeroed() };
                // `wasm_trap_new` requires a NUL-terminated message. Without the
                // NUL it panics, and because it is an `extern "C"` function the
                // panic cannot unwind and the process aborts.
                let message = format!("{USER_ERROR_MARKER}{err_ptr:p}\0").into_bytes();
                unsafe {
                    // `wasm_byte_vec_new` copies the bytes.
                    wasm_byte_vec_new(&mut data, message.len(), message.as_ptr() as _);
                }
                let store = store.as_store_mut();
                let trap = unsafe { wasm_trap_new(store.inner.store.as_wasmi().inner, &data) };
                unsafe { wasm_byte_vec_delete(&mut data) };
                trap
            }
        }
    }

    // pub unsafe fn deserialize_from_wasm_trap(trap: *mut wasm_trap_t) -> Self {
    //     let mut data = std::mem::zeroed();
    //     wasm_trap_message(trap, data);
    //     println!("data: {:p}", data);

    //     std::ptr::read(data as *const _)
    // }
}

impl From<*mut wasm_trap_t> for Trap {
    fn from(value: *mut wasm_trap_t) -> Self {
        let message = trap_message(value);

        if let Some(addr) = user_error_address(&message) {
            // The address was written by `into_wasm_trap` from `Box::into_raw`,
            // and each trap is read back once, so this takes ownership once.
            let err: Box<dyn Error + Send + Sync + 'static> = unsafe {
                *Box::from_raw(addr as *mut Box<dyn Error + Send + Sync + 'static>)
            };
            // The trap carried only the address. No caller uses it after this.
            unsafe { wasm_trap_delete(value) };

            Self {
                inner: InnerTrap::User(err),
            }
        } else {
            Self {
                inner: InnerTrap::CApi(value),
            }
        }
    }
}

impl std::error::Error for Trap {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match &self.inner {
            InnerTrap::User(err) => Some(&**err),
            _ => None,
        }
    }
}

impl std::fmt::Display for Trap {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.inner {
            InnerTrap::User(e) => write!(f, "{e}"),
            InnerTrap::CApi(value) => write!(f, "wasm-c-api trap: {}", trap_message(*value)),
        }
    }
}

impl std::fmt::Debug for Trap {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.inner {
            InnerTrap::User(e) => write!(f, "{e}"),
            InnerTrap::CApi(value) => write!(f, "wasm-c-api trap: {}", trap_message(*value)),
        }
    }
}

impl From<Trap> for crate::RuntimeError {
    fn from(trap: Trap) -> Self {
        if trap.is::<Self>() {
            return trap.downcast::<Self>().unwrap();
        }

        Self::new_from_source(crate::BackendTrap::Wasmi(trap), vec![], None)
    }
}

#[cfg(test)]
mod tests {
    use super::user_error_address;

    #[test]
    fn reads_the_address_from_the_debug_form() {
        assert_eq!(
            user_error_address("Error { kind: Message(\"🐛0x7f00dead\") }"),
            Some(0x7f00dead)
        );
    }

    #[test]
    fn ignores_other_messages() {
        assert_eq!(user_error_address("Error { kind: TrapCode(UnreachableCodeReached) }"), None);
        assert_eq!(user_error_address("Error { kind: Message(\"🐛0x\") }"), None);
        // Other text around the marker is not an address.
        assert_eq!(user_error_address("🐛0x10"), None);
        assert_eq!(user_error_address("Error { kind: Message(\"x🐛0x10\") }"), None);
        assert_eq!(user_error_address("Error { kind: Message(\"🐛0x10 y\") }"), None);
    }
}
