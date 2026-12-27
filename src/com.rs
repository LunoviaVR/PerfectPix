//! Calling COM and Windows Runtime objects through their method tables.

use std::ffi::c_void;

use crate::win32::*;

/// One reference to a COM object, released when dropped.
pub struct Com(*mut c_void);

/// Arguments for a method: a tuple whose types match the C declaration in size.
pub trait Args {
    /// # Safety
    /// `f` must be a method of `this` that takes exactly these arguments.
    unsafe fn invoke(self, f: *const c_void, this: *mut c_void) -> HRESULT;
}

macro_rules! args {
    ($($($t:ident)*;)+) => {$(
        #[allow(non_snake_case)]
        impl<$($t),*> Args for ($($t,)*) {
            unsafe fn invoke(self, f: *const c_void, this: *mut c_void) -> HRESULT {
                let ($($t,)*) = self;
                unsafe {
                    let f: unsafe extern "system" fn(*mut c_void $(, $t)*) -> HRESULT = std::mem::transmute(f);
                    f(this $(, $t)*)
                }
            }
        }
    )+};
}

args! { ; A; A B; A B C; A B C D; A B C D E; A B C D E F; A B C D E F G H; }

impl Com {
    /// Takes over a reference that Windows handed out.
    pub fn own(p: *mut c_void) -> Option<Com> {
        (!p.is_null()).then_some(Com(p))
    }

    /// Runs a function that returns an object through its last argument.
    pub fn made(f: impl FnOnce(*mut *mut c_void) -> HRESULT) -> Result<Com, String> {
        let mut p = std::ptr::null_mut();
        check(f(&mut p))?;
        Com::own(p).ok_or_else(|| "Windows returned nothing.".into())
    }

    pub fn raw(&self) -> *mut c_void {
        self.0
    }

    /// Calls method number `i`, counted from `QueryInterface` as 0.
    ///
    /// # Safety
    /// The method must exist and take these arguments.
    pub unsafe fn call(&self, i: usize, args: impl Args) -> HRESULT {
        unsafe {
            let table = *(self.0 as *const *const *const c_void);
            args.invoke(*table.add(i), self.0)
        }
    }

    pub fn cast(&self, iid: &GUID) -> Result<Com, String> {
        Com::made(|p| unsafe { self.call(0, (iid as *const GUID, p)) })
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        unsafe { self.call(2, ()) };
    }
}

/// Turns a failed call into something that can be shown.
pub fn check(hr: HRESULT) -> Result<(), String> {
    if hr >= 0 { Ok(()) } else { Err(format!("Windows error 0x{:08X}.", hr as u32)) }
}

/// Finds a function in a system library that some editions of Windows leave out.
///
/// # Safety
/// `F` must be the function's real signature.
pub unsafe fn import<F: Copy>(dll: &str, name: &std::ffi::CStr) -> Option<F> {
    const { assert!(size_of::<F>() == size_of::<usize>()) };
    const SYSTEM32: u32 = 0x800;
    unsafe {
        let lib = LoadLibraryExW(wide(dll).as_ptr(), 0, SYSTEM32);
        let f = if lib != 0 { GetProcAddress(lib, name.as_ptr().cast()) } else { std::ptr::null() };
        (!f.is_null()).then(|| std::mem::transmute_copy(&f))
    }
}
