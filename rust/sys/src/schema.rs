use std::ffi::{c_char, c_void};

use fsspec_rs::FsResult;

use crate::{arg, check, foreign, fsspec_status, fsspec_string};

type Lookup = unsafe extern "C" fn(*const c_char, usize, *mut fsspec_string) -> fsspec_status;

/// Inspect a factory in the linked shared registry without opening it.
/// Returns `None` if the factory has no schema or the loaded library does not
/// provide schema lookup. This does not add a required link-time symbol.
pub fn storage_options_schema(protocol: &str) -> FsResult<Option<String>> {
    let Some(lookup) = lookup() else {
        return Ok(None);
    };
    let (protocol, len) = arg(protocol);
    let mut schema = fsspec_string::null();
    check(
        unsafe { lookup(protocol, len, &mut schema) },
        "fsspec_storage_options_schema",
    )?;
    Ok((!schema.data.is_null()).then(|| unsafe { foreign::take_string(schema) }))
}

#[cfg(all(unix, not(target_arch = "wasm32")))]
fn lookup() -> Option<Lookup> {
    use std::ffi::c_int;
    use std::mem::{transmute, MaybeUninit};

    use crate::ffi;

    #[repr(C)]
    struct DlInfo {
        name: *const c_char,
        base: *mut c_void,
        symbol_name: *const c_char,
        symbol_address: *mut c_void,
    }

    #[cfg_attr(any(target_os = "linux", target_os = "android"), link(name = "dl"))]
    extern "C" {
        fn dladdr(address: *const c_void, info: *mut DlInfo) -> c_int;
        fn dlopen(name: *const c_char, mode: c_int) -> *mut c_void;
        fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void;
        fn dlclose(handle: *mut c_void) -> c_int;
    }

    const RTLD_LAZY: c_int = 1;

    // Use the same library that owns the mandatory entry point. A global search
    // could miss a locally loaded owner or find an unrelated copy of libfsspec.
    unsafe {
        let mut owner = MaybeUninit::<DlInfo>::uninit();
        if dladdr(ffi::fsspec_protocols as *const c_void, owner.as_mut_ptr()) == 0 {
            return None;
        }
        let owner = owner.assume_init();
        if owner.name.is_null() {
            return None;
        }
        let handle = dlopen(owner.name, RTLD_LAZY);
        if handle.is_null() {
            return None;
        }
        let symbol = dlsym(handle, c"fsspec_storage_options_schema".as_ptr());
        let mut found = MaybeUninit::<DlInfo>::uninit();
        let same_owner = !symbol.is_null()
            && dladdr(symbol, found.as_mut_ptr()) != 0
            && found.assume_init().base == owner.base;
        // The mandatory linkage keeps the owner loaded.
        dlclose(handle);
        same_owner.then(|| transmute::<*mut c_void, Lookup>(symbol))
    }
}

#[cfg(windows)]
fn lookup() -> Option<Lookup> {
    use std::{mem::transmute, ptr};

    extern "C" {
        // The import library already provides this slot for the mandatory
        // entry point. Taking the function's address can give a caller thunk
        // instead of the address in the DLL.
        #[cfg_attr(target_arch = "x86", link_name = "\x01__imp__fsspec_protocols")]
        #[cfg_attr(not(target_arch = "x86"), link_name = "__imp_fsspec_protocols")]
        static IMPORTED_PROTOCOLS: *const c_void;
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn GetModuleHandleExW(flags: u32, address: *const c_void, module: *mut *mut c_void) -> i32;
        fn GetProcAddress(module: *mut c_void, name: *const c_char) -> *mut c_void;
    }

    const UNCHANGED_REFCOUNT: u32 = 2;
    const FROM_ADDRESS: u32 = 4;
    unsafe {
        let anchor = IMPORTED_PROTOCOLS;
        let mut owner = ptr::null_mut();
        if anchor.is_null()
            || GetModuleHandleExW(UNCHANGED_REFCOUNT | FROM_ADDRESS, anchor, &mut owner) == 0
        {
            return None;
        }
        let symbol = GetProcAddress(owner, c"fsspec_storage_options_schema".as_ptr());
        let mut found = ptr::null_mut();
        let same_owner = !symbol.is_null()
            && GetModuleHandleExW(UNCHANGED_REFCOUNT | FROM_ADDRESS, symbol, &mut found) != 0
            && found == owner;
        same_owner.then(|| transmute::<*mut c_void, Lookup>(symbol))
    }
}

#[cfg(not(any(windows, all(unix, not(target_arch = "wasm32")))))]
fn lookup() -> Option<Lookup> {
    None
}
