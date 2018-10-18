extern crate md5;
extern crate chrono;

// see: https://boats.gitlab.io/failure/
#[macro_use] extern crate failure;
use failure::Error;

use std::io;
use std::io::prelude::*;
use std::fs::File;
use std::ffi::CStr;
use std::os::raw::{c_char, c_uchar, c_int, c_void};
use std::ptr;

use std::path::Path;
use std::collections::HashMap;
use chrono::{TimeZone, Local};

const VMA_HEADER_MIN_SIZE: usize = 4096*3; // sizeof(VmaHeader)
const VMA_HEADER_MAX_SIZE: usize = 4096*1024; // fixme:??

const VMA_MAGIC: [u8; 4] = *b"VMA\0";
const VMA_EXTENT_MAGIC: [u8; 4] = *b"VMAE";

const VMA_BLOCK_BITS: usize = 12;
const VMA_BLOCK_SIZE: usize = (1<<VMA_BLOCK_BITS);
const VMA_CLUSTER_BITS: usize = (VMA_BLOCK_BITS+4);
const VMA_CLUSTER_SIZE: usize = (1<<VMA_CLUSTER_BITS);

const VMA_EXTENT_HEADER_SIZE: usize = 512;
const VMA_BLOCKS_PER_EXTENT: usize = 59;
const VMA_MAX_EXTENT_SIZE: usize = (VMA_EXTENT_HEADER_SIZE+VMA_CLUSTER_SIZE*VMA_BLOCKS_PER_EXTENT);

const VMA_MAX_CONFIGS: usize = 256;

static VMA_ZERO_CLUSTER: [u8; VMA_CLUSTER_SIZE] = [0u8; VMA_CLUSTER_SIZE];

#[derive(Debug)]
struct VmaDeviceInfo {
    size: usize, // device size in bytes
    devname: String,
}

type VmaReaderCallback = fn(reader: &VmaReader, dev_id: usize, offset: usize, buffer: &[u8]) -> Result<(), Error>;
type VmaReaderCCallback = extern fn(cbdata: *const c_void, dev_id: usize,  offset: usize, buffer: *const c_uchar, buffer_len: usize) -> c_int;

pub struct VmaReader {
    fh: Box<Read>,
    device_info: Vec<Option<VmaDeviceInfo>>,
    vmstate_stream: usize,
    restore_callback: VmaReaderCallback,
    c_callback: Option<VmaReaderCCallback>,
    c_callback_data: *const c_void,
    config_data: HashMap<String, Vec<u8>>,
    pub version: u32,
    pub ctime: i64,
    pub uuid: [u8; 16],
}

#[derive(Debug)]
#[repr(C)]
struct VmaDeviceInfoHeader {
    devname_ptr: u32, // offset into blob_buffer table
    reserved0: u32,
    size: u64, // device size in bytes
    reserved1: u64,
    reserved2: u64,
}


#[repr(C)]
struct VmaHeader {
    magic: [u8; 4],
    version: u32,
    uuid: [u8; 16],
    ctime: i64,
    md5sum: [u8; 16],

    blob_buffer_offset: u32,
    blob_buffer_size: u32,
    header_size: u32,

    reserved: [u8; 1984],

    config_names: [u32; VMA_MAX_CONFIGS], /* offset into blob_buffer table */
    config_data: [u32; VMA_MAX_CONFIGS],  /* offset into blob_buffer table */

    reserved1: u32,
    dev_info: [VmaDeviceInfoHeader; 256],
}

#[repr(C)]
struct VmaExtentHeader {
    magic: [u8; 4],
    reserved1: u16,
    block_count: u16,
    uuid: [u8; 16],
    md5sum: [u8;16],
    blockinfo: [u64; VMA_BLOCKS_PER_EXTENT],
}


impl VmaReader {
    pub fn default_callback(reader: &VmaReader, dev_id: usize, offset: usize, buffer: &[u8]) -> Result<(), Error> {
        eprintln!("Default callback: {} offset {} len {}", dev_id, offset, buffer.len());

        if let Some(callback) = reader.c_callback {
            if callback(reader.c_callback_data, dev_id, offset, buffer.as_ptr(), buffer.len()) != 0 {
                bail!("Got error from C restore callback - aborting.");
            }
        }

        Ok(())
    }

    pub fn new_from_path(path: &Path) -> Result<VmaReader, Error> {
        let fh = File::open(path)?;

        VmaReader::new(Box::new(fh))
    }

    pub fn new(fh: Box<Read>) -> Result<VmaReader, Error> {

        let mut device_info = Vec::new();
        for _ in 0..256 { device_info.push(None) }

        let mut res = VmaReader {
            fh,
            device_info: device_info,
            vmstate_stream: 0,
            config_data: HashMap::new(),
            version: 0,
            ctime: 0,
            uuid: Default::default(),
            restore_callback: VmaReader::default_callback,
            c_callback: None,
            c_callback_data: ptr::null(),
        };

        res.read_header()?;

        return Ok(res);
    }

    pub fn set_callback(&mut self, callback: VmaReaderCallback) {
        self.restore_callback = callback;
    }

    pub fn set_c_callback(&mut self, callback_data: *const c_void, callback: VmaReaderCCallback) {
        self.c_callback = Some(callback);
        self.c_callback_data = callback_data;
    }

    fn read_header(&mut self) -> Result<(), Error> {
        eprintln!("enter read_header");

        let header_size = ::std::mem::size_of::<VmaHeader>();
        if header_size != VMA_HEADER_MIN_SIZE {
            bail!("Detected unexpected header size {} - internal error", header_size);
        }

        let mut buffer = vec![0u8; VMA_HEADER_MIN_SIZE];
        self.fh.read_exact(&mut buffer).
            or_else(|err| Err(format_err!("Can't read vma header - {}", err)))?;

        let head = unsafe { &mut * (buffer.as_ptr() as *mut VmaHeader) };

        let mut md5ctx = md5::Context::new();

        let stored_md5sum = head.md5sum;
        head.md5sum = [0u8; 16];

        md5ctx.consume(&buffer);

        if head.magic != VMA_MAGIC {
            bail!("Not a vma file - wrong magic number.");
        }

        self.uuid = head.uuid;

        self.version = u32::from_be(head.version);
        self.ctime = i64::from_be(head.ctime);

        head.blob_buffer_offset = u32::from_be(head.blob_buffer_offset);
        head.blob_buffer_size = u32::from_be(head.blob_buffer_size);
        head.header_size = u32::from_be(head.header_size);

        if (head.header_size as usize) > VMA_HEADER_MAX_SIZE ||
            (head.header_size as usize) < VMA_HEADER_MIN_SIZE
        {
            bail!("Wrong vma header size {}", head.header_size);
        }

        if (head.blob_buffer_offset as usize) < VMA_HEADER_MIN_SIZE {
            bail!("Wrong vma blob buffer offset {}", head.blob_buffer_offset);
        }

        if (head.blob_buffer_offset + head.blob_buffer_size) > head.header_size {
            bail!("Wrong vma blob buffer size {}", head.blob_buffer_size);
        }

        let need = (head.header_size as usize) - VMA_HEADER_MIN_SIZE;
        let mut header_data = Vec::new();
        header_data.resize(need, 0u8);

        self.fh.read_exact(&mut header_data).
            or_else(|err| Err(format_err!("Can't read vma header data - {}", err)))?;

        md5ctx.consume(&header_data);

        if stored_md5sum != md5ctx.compute().0 {
            bail!("Wrong vma header checksum");
        }

        let mut bstart = (head.blob_buffer_offset as usize) + 1 - VMA_HEADER_MIN_SIZE;
        let bend = (head.blob_buffer_offset as usize) + (head.blob_buffer_size as usize) - VMA_HEADER_MIN_SIZE;

        eprintln!("BSTART {} BEND {}", bstart, bend);

        let mut blobs: HashMap<u32, &[u8]> = HashMap::new();

        while (bstart + 2) <= bend {
            let size = (header_data[bstart] as usize) + (header_data[bstart+1] as usize)*256;

            let start = bstart + 2;

            if start+size > bend {
                bail!("Malformed blob store - blob size to large");
            }

            let data = &header_data[start..start+size];

            blobs.insert(bstart as u32, data);
            bstart += size + 2;
        }

        for (i, dih) in head.dev_info.iter_mut().enumerate() {
            dih.devname_ptr = u32::from_be(dih.devname_ptr);
            dih.size = u64::from_be(dih.size);
            if i == 0 { continue; } // Note: dev_info[0] is never used
            if dih.size == 0 || dih.devname_ptr == 0 { continue }

            let data = blobs.get(&dih.devname_ptr).
                ok_or(format_err!("unable to lookup name for device {} at pos {}", i, dih.devname_ptr))?;

            let devname = String::from_utf8(data.to_vec()).
                or_else(|err| Err(format_err!("Cant decode device name, {}", err)))?;

            if devname == "vmstate" {
                self.vmstate_stream = i;
            }

            self.device_info[i] = Some(VmaDeviceInfo { devname, size: dih.size as usize });
        }

        for i in 0..VMA_MAX_CONFIGS {
            let name_idx = u32::from_be(head.config_names[i]);
            let data_idx = u32::from_be(head.config_data[i]);

            if name_idx == 0 || data_idx == 0 { continue; }

            let name_blob = blobs.get(&name_idx).
                ok_or(format_err!("unable to lookup config name at pos {}", name_idx))?;

            let config_name = String::from_utf8(name_blob.to_vec()).
                or_else(|err| Err(format_err!("Cant decode config name, {}", err)))?;

            let data_blob = blobs.get(&data_idx).
                ok_or(format_err!("unable to lookup config data at pos {}", data_idx))?;

            self.config_data.insert(config_name, data_blob.to_vec());
        }

        return Ok(());
    }

    fn next_extent_size(buffer: &[u8], offset: usize) -> Result<usize, Error> {

        if buffer.len() < (offset + ::std::mem::size_of::<VmaExtentHeader>()) {
            bail!("Unable to read vma extent header - buffer too small (internal error).");
        }

        let head = unsafe { &mut * (buffer.as_ptr().add(offset) as *mut VmaExtentHeader) };

        if head.magic != VMA_EXTENT_MAGIC {
            bail!("Wrong vma extent header magic.");
        }

        let block_count = u16::from_be(head.block_count) as usize;
        let extent_size = VMA_EXTENT_HEADER_SIZE + block_count*VMA_BLOCK_SIZE;

        if extent_size > VMA_MAX_EXTENT_SIZE {
            bail!("Wrong vma extent size {} ({} blocks)", extent_size, block_count);
        }

        Ok(extent_size)
    }

    fn decode_extent_head<'a>(&self, buffer: &'a mut [u8], offset: usize) -> Result<(&'a VmaExtentHeader, &'a [u8]), Error> {

        if buffer.len() < (offset + ::std::mem::size_of::<VmaExtentHeader>()) {
            bail!("Unable to read vma extent header - buffer too small (internal error).");
        }

        let head = unsafe { &mut * (buffer.as_ptr().add(offset) as *mut VmaExtentHeader) };

        if head.magic != VMA_EXTENT_MAGIC {
            bail!("Wrong vma extent header magic.");
        }

        let stored_md5sum = head.md5sum;
        head.md5sum = [0u8; 16]; // fixme: this modifies the buffer!!

        let md5sum = md5::compute(&buffer[offset..offset+VMA_EXTENT_HEADER_SIZE]).0;

        if stored_md5sum != md5sum {
            bail!("Wrong vma extent header checksum.");
        }

        if head.uuid != self.uuid {
            bail!("Wrong vma extent header uuid.");
        }

        head.block_count = u16::from_be(head.block_count);

        for i in 0..head.blockinfo.len() {
            head.blockinfo[i] = u64::from_be(head.blockinfo[i]);
        }
        let extent_size = VMA_EXTENT_HEADER_SIZE + (head.block_count as usize)*VMA_BLOCK_SIZE;

        if extent_size > VMA_MAX_EXTENT_SIZE {
            bail!("Wrong vma extent size {} ({} blocks)", extent_size, head.block_count);
        }

        if buffer.len() < (offset + extent_size) {
            bail!("Unable to read vma extent - buffer too small (internal error).");
        }

        Ok((head, &buffer[offset..offset + extent_size]))
    }

    fn fill_buffer(&mut self, buffer: &mut [u8], min: usize, current_pos: usize) -> Result<usize, Error> {
        let mut pos = current_pos;
        loop {
            let bytes = match self.fh.read(&mut buffer[pos..]) {
                Err(err) => {
                    if err.kind() == io::ErrorKind::Interrupted { continue; };
                    bail!("vma read error: {}", err);
                },

                Ok(bytes) => bytes,
            };

            pos += bytes;
            if min < pos || bytes == 0 { break; }
        }

        return Ok(pos);
    }

    fn restore_extent(&self, head: &VmaExtentHeader, buffer: &[u8]) -> Result<(), Error> {

        eprintln!("restore extent start");

        let mut start = VMA_EXTENT_HEADER_SIZE;

        for i in 0..VMA_BLOCKS_PER_EXTENT {
            let block_info = head.blockinfo[i];
            let cluster_num = block_info & 0x0ffffffff;
            let dev_id : usize = ((block_info >> 32) & 0xff) as usize;
            let mask: u16 = (block_info >> (32+16)) as u16;

            if dev_id == 0 { continue }; // unused blockinfo
            if dev_id > 255 { // never happens
                bail!("Got unexpected dev_id {}, dev_id - internal error");
            }

            let device_info = match &self.device_info[dev_id] {
                Some(ref info) => info,
                None => bail!("Detected unregistered dev_id '{}' inside vma extent header", dev_id),
            };

            eprintln!("block_info: {:X} cluster_num  {} dev_id {} mask {:X}", block_info, cluster_num, device_info.devname, mask);

            let offset = (cluster_num as usize) * VMA_CLUSTER_SIZE;

            if dev_id != self.vmstate_stream {
                if (offset + VMA_CLUSTER_SIZE) > device_info.size {
                    bail!("Got wrong block address - write beyond end.");
                }
            }

            /* try to write whole clusters to speedup restore */
            if mask == 0 {
                (self.restore_callback)(&self, dev_id, offset, &VMA_ZERO_CLUSTER)?;
            } else if mask == 0xffff {
                let size = VMA_CLUSTER_SIZE;
                if (start + size) > buffer.len() {
                    bail!("Detected short vma extent - too many blocks.");
                }
                (self.restore_callback)(&self, dev_id, offset, &buffer[start..start+size])?;
                start+= size;
            } else {
                let mut tmp_buffer = vec![0u8; VMA_CLUSTER_SIZE];

                let src = buffer.as_ptr();
                let dest = tmp_buffer.as_mut_ptr();

                for i in 0..16 {
                    if (mask & (1<<i)) != 0 {
                        let size = VMA_BLOCK_SIZE;
                        if (start + size) > buffer.len() {
                            bail!("Detected short vma extent - too many blocks.");
                        }
                        unsafe { std::ptr::copy(src.add(start), dest.add(i*VMA_BLOCK_SIZE), VMA_BLOCK_SIZE); }
                        start += size;
                    }
                }
                (self.restore_callback)(&self, dev_id, offset, &tmp_buffer)?;
            }
        }

        return Ok(())
    }

    pub fn restore(&mut self) -> Result<(), Error> {
        eprintln!("Starting restore");

        let mut buffer = vec![0u8; VMA_MAX_EXTENT_SIZE];

        let mut read_count = 0;

        let mut buffer_pos = 0;

        loop {
            read_count += 1;

            buffer_pos = self.fill_buffer(&mut buffer, VMA_EXTENT_HEADER_SIZE, buffer_pos)?;

            eprintln!("Buffer Length: {}", buffer_pos);
            if buffer_pos < VMA_EXTENT_HEADER_SIZE {
                if buffer_pos != 0 {
                    bail!("Got unexpected end of file.");
                }
                break;
            }

            // make sure we have at least the first extent
            {
                let extent_size = VmaReader::next_extent_size(&buffer, 0)?;

                if buffer_pos < extent_size {  // read more bytes - FIXME - is this correct?
                    buffer_pos = self.fill_buffer(&mut buffer, extent_size, buffer_pos)?;
                    if buffer_pos < extent_size {
                        bail!("Got unexpected end of file.");
                    }
                    //bail!("TEST THIS FIRST");
                }
            }

            let mut cursor = 0;

            loop {

                { // limit mut borrow scope
                    let (head, extent_buffer) = self.decode_extent_head(&mut buffer, cursor)?;

                    eprintln!("EXTENT: CURSOR {} SIZE {} BUFFER {}", cursor, extent_buffer.len(), buffer_pos);

                    self.restore_extent(head, extent_buffer)?;

                    cursor += extent_buffer.len();
                }

                if buffer_pos > (cursor + VMA_EXTENT_HEADER_SIZE) {
                    let extent_size = VmaReader::next_extent_size(&buffer, cursor)?;
                    if cursor + extent_size < buffer_pos {
                        // current buffer contain at least another extent - continue
                        eprintln!("TEST EXTENT: BLOCK {} SIZE {}", buffer_pos, extent_size );
                    } else {
                        break;
                    }
                } else {
                    break;
                }
            }

            if buffer_pos > cursor {
                eprintln!("COPY {} bytes", buffer_pos - cursor);
                let ptr = buffer.as_mut_ptr();
                unsafe { std::ptr::copy(ptr.add(cursor), ptr, buffer_pos - cursor); }
                buffer_pos = buffer_pos - cursor;
            } else {
                buffer_pos = 0;
            }
        }

        eprintln!("READ COUNT {}", read_count);

        Ok(())
    }

    pub fn print_content(&mut self) {

        for (name, cdata) in self.config_data.iter() {
            println!("CFG: size: {} name: {}", cdata.len(), name);
        }

        for i in 1..255 {
            if let Some(ref info) = self.device_info[i] {
                if i == self.vmstate_stream {
                    println!("VMSTATE: dev_id={} memory: {}", i, info.size);
                } else {
                    println!("DEV: dev_id={} size: {} devname: {}", i, info.size, info.devname);
                }
            }
        }

        println!("CTIME: {}", chrono::Local.timestamp(self.ctime, 0).format("%c"));
    }
}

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

    if let Err(err) = vma.read_header() {
        // fixme: error
        return -1 as c_int;
    }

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
