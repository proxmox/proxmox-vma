use std::os::raw::{c_char, c_uchar, c_int, c_void};
use std::ptr;
use std::ffi::{CStr, CString};

use std::path::Path;

use super::vmareader::*;

pub type VmaReaderCCallback = extern fn(cbdata: *const c_void, dev_id: usize,  offset: usize, buffer: *const c_uchar, buffer_len: usize) -> c_int;

#[repr(C)]
pub struct VmaReaderCDeviceInfo {
    size: u64,
    devname: *mut c_char,
}

#[no_mangle]
pub extern "C" fn vma_destroy_error(ptr: * mut c_char) {
    unsafe { CString::from_raw(ptr); }
}

macro_rules! raise_error_null {
    ($error:ident, $err:expr) => {{
        let errmsg = CString::new($err.to_string()).unwrap(); // fixme
        unsafe { *$error =  errmsg.into_raw(); }
        return ptr::null_mut();
    }}
}

macro_rules! raise_error_int {
    ($error:ident, $err:expr) => {{
        let errmsg = CString::new($err.to_string()).unwrap(); // fixme
        unsafe { *$error =  errmsg.into_raw(); }
        return -1 as c_int;
    }}
}

#[no_mangle]
pub extern "C" fn vma_reader_create(ptr: *const c_char, error: * mut * mut c_char) -> *mut VmaReader {
    let cstr = unsafe { CStr::from_ptr(ptr) };

    let path = match cstr.to_str() {
        Ok(s) => {
            Path::new(s)
        }
        Err(err) => {
            raise_error_null!(error, err);
        }
    };

    let vma = match VmaReader::new_from_path(path) {
        Ok(vma) => vma,
        Err(err) => {
            raise_error_null!(error, err);
        }
    };

    let mybox = Box::new(vma);

    Box::into_raw(mybox)
}

#[no_mangle]
pub extern "C" fn vma_reader_verify(vma: *mut VmaReader, error: * mut * mut c_char) -> c_int {

    assert!(!vma.is_null());

    let vma = unsafe { &mut *vma };

    if let Err(err) = vma.verify() {
        raise_error_int!(error, err);
    }

    return 0 as c_int;
}

#[no_mangle]
pub extern "C" fn vma_reader_restore(
    vma: *mut VmaReader, callback_data: *const c_void,
    callback: VmaReaderCCallback, error: * mut * mut c_char) -> c_int {

    assert!(!vma.is_null());

    let vma = unsafe { &mut *vma };

    if let Err(err) = vma.restore(|_reader, dev_id, offset, buffer| {
        let res = callback(callback_data, dev_id, offset, buffer.as_ptr(), buffer.len());
        if res != 0 {
            bail!("Got error {} from C restore callback - aborting.", res);
        }
        Ok(())
    }) {
        raise_error_int!(error, err);
    }

    return 0 as c_int;
}

#[no_mangle]
pub extern "C" fn vma_reader_get_device_info(vma: *mut VmaReader, dev_id: usize) -> *mut VmaReaderCDeviceInfo {
    assert!(!vma.is_null());

    let vma = unsafe { &mut *vma };

    if let Some((size, devname)) = vma.device_info(dev_id) {
        let cname = unsafe { CString::from_vec_unchecked(devname.into_bytes()) };
        let info = Box::new(VmaReaderCDeviceInfo {
            size: size,
            devname: cname.into_raw(),
        });
        return Box::into_raw(info);
    }

    return ptr::null_mut();
}

#[no_mangle]
pub extern "C" fn vma_reader_destroy_device_info(device_info: *mut VmaReaderCDeviceInfo) {

    if device_info.is_null() { return; }

    unsafe {
        let me = Box::from_raw(device_info);
        CString::from_raw(me.devname);
    } // drop it
}

#[no_mangle]
pub extern "C" fn vma_reader_print_content(vma: *mut VmaReader) {
    assert!(!vma.is_null());

    let vma = unsafe { &mut *vma };

    vma.print_content();
}

#[no_mangle]
pub extern "C" fn vma_reader_destroy(vma: *mut VmaReader) {

    if vma.is_null() { return; }

    // convert the raw pointer back to a Box<VmaReader>
    unsafe { Box::from_raw(vma); } // drop it
}
