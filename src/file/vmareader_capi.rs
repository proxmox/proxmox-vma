use std::os::raw::{c_char, c_uchar, c_int, c_void};
use std::ptr;
use std::ffi::CStr;

use std::path::Path;

use super::vmareader::*;



#[no_mangle]
pub extern "C" fn vma_reader_create(ptr: *const c_char) -> *mut VmaReader {
    let cstr = unsafe { CStr::from_ptr(ptr) };

    let path = match cstr.to_str() {
        Ok(s) => {
            Path::new(s)
        }
        Err(_) => {
            return ptr::null_mut();
        }
    };

    let vma = match VmaReader::new_from_path(path) {
        Ok(vma) => vma,
        Err(_) => {
            return ptr::null_mut();
        }
    };

    let mybox = Box::new(vma);

    Box::into_raw(mybox)
}

#[no_mangle]
pub extern "C" fn vma_reader_set_callback(vma: *mut VmaReader, callback_data: *const c_void, callback: VmaReaderCCallback) {
    assert!(!vma.is_null());

    let vma = unsafe { &mut *vma };

    vma.set_c_callback(callback_data, callback);
}

#[no_mangle]
pub extern "C" fn vma_reader_restore(vma: *mut VmaReader) -> c_int {
    if vma.is_null() {
        // fixme: error
        return -1 as c_int;
    }

    let vma = unsafe { &mut *vma };

    if let Err(err) = vma.restore() {
        // fixme: error
        return -1 as c_int;
    }

    return 0 as c_int;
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
