use std::{
    error::Error,
    ffi::{CStr, c_char},
};

use crate::{
    AsStoreMut,
    wasmi::{bindings::*, vm::VMExceptionRef},
};

/// Prefix of the trap message that carries the address of a user error.
const USER_ERROR_MARKER: &str = "🐛";

/// Reads the user error address out of a trap message that `into_wasm_trap`
/// built. `wasm_trap_message` returns the `Debug` form of the wasmi error, for
/// example `Error { kind: Message("🐛0x7f…") }`, so the marker is searched
/// for, not expected at the start.
fn user_error_address(message: &str) -> Option<usize> {
    let rest = &message[message.find(USER_ERROR_MARKER)? + USER_ERROR_MARKER.len()..];
    let rest = rest.strip_prefix("0x")?;
    let end = rest
        .find(|c: char| !c.is_ascii_hexdigit())
        .unwrap_or(rest.len());
    usize::from_str_radix(&rest[..end], 16).ok()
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
        let message = unsafe {
            let mut message = std::mem::zeroed();
            wasm_trap_message(value, &mut message);

            CStr::from_ptr(message.data as *const c_char)
                .to_str()
                .unwrap()
        };

        if let Some(addr) = user_error_address(message) {
            // The address was written by `into_wasm_trap` from `Box::into_raw`,
            // and each trap is read back once, so this takes ownership once.
            let err: Box<dyn Error + Send + Sync + 'static> = unsafe {
                *Box::from_raw(addr as *mut Box<dyn Error + Send + Sync + 'static>)
            };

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
            InnerTrap::CApi(value) => {
                // let message: wasm_message_t;
                // wasm_trap_message(value, &mut message);
                let mut out = unsafe {
                    let mut vec: wasm_byte_vec_t = Default::default();
                    wasm_byte_vec_new_empty(&mut vec);
                    &mut vec as *mut _
                };
                unsafe { wasm_trap_message(*value, out) };
                let cstr = unsafe { CStr::from_ptr((*out).data) };
                write!(f, "wasm-c-api trap: {}", cstr.to_str().unwrap())
            }
        }
    }
}

impl std::fmt::Debug for Trap {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.inner {
            InnerTrap::User(e) => write!(f, "{e}"),
            InnerTrap::CApi(value) => {
                // let message: wasm_message_t;
                // wasm_trap_message(value, &mut message);
                let mut out = unsafe {
                    let mut vec: wasm_byte_vec_t = Default::default();
                    wasm_byte_vec_new_empty(&mut vec);
                    &mut vec as *mut _
                };
                unsafe { wasm_trap_message(*value, out) };
                let cstr = unsafe { CStr::from_ptr((*out).data) };
                write!(f, "wasm-c-api trap: {}", cstr.to_str().unwrap())
            }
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
        assert_eq!(user_error_address("🐛0x10"), Some(0x10));
    }

    #[test]
    fn ignores_other_messages() {
        assert_eq!(user_error_address("Error { kind: TrapCode(UnreachableCodeReached) }"), None);
        assert_eq!(user_error_address("🐛"), None);
        assert_eq!(user_error_address("🐛0x"), None);
    }
}
