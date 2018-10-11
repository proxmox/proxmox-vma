extern crate md5;

use std::io;
use std::io::prelude::*;
use std::process;
use std::fs::File;
use std::slice;
//use std::str;

use std::path::Path;
use std::collections::HashMap;

const VMA_HEADER_MIN_SIZE: usize = 4096*3; // sizeof(VmaHeader)
const VMA_HEADER_MAX_SIZE: usize = 4096*1024; // fixme:??

const VMA_MAGIC: [u8; 4] = [b'V', b'M', b'A', 0x00 ];
const VMA_MAX_CONFIGS: usize = 256;

#[derive(Debug)]
struct VmaDeviceInfo {
    size: u64, // device size in bytes
    devname: String,
}

pub struct VmaReader {
    fh: File,
    blobs: HashMap<u32, Vec<u8>>,
    devinfo: Vec<Option<VmaDeviceInfo>>,
    vmstate_stream: usize,
    config_data: HashMap<String, Vec<u8>>,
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
    ctime: u64,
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

impl VmaReader {
    fn new(path: &Path) -> Result<VmaReader, String> {
        eprintln!("read_vma from {:?}", path);

        let fh = File::open(path).or_else(|err| Err(err.to_string()) )?;

        let mut devinfo = Vec::new();
        for _ in 0..256 { devinfo.push(None) }

        let res = VmaReader {
            fh,
            blobs: HashMap::new(),
            devinfo: devinfo,
            vmstate_stream: 0,
            config_data: HashMap::new(),
        };

        return Ok(res);
    }

    fn get_header(&mut self) -> Result<VmaHeader, String> {
        eprintln!("enter get_header");

        self.fh.seek(io::SeekFrom::Start(0)).or_else(|err| Err(err.to_string()) )?;

        let header_size = ::std::mem::size_of::<VmaHeader>();
        if header_size != VMA_HEADER_MIN_SIZE {
            return Err(format!("Detected unexpected header size {} - internal error", header_size));
        }

        let mut head : VmaHeader;

        let mut md5ctx = md5::Context::new();

        let stored_md5sum;

        unsafe {
            head = ::std::mem::uninitialized();
            let mut buffer = slice::from_raw_parts_mut(&mut head as *mut VmaHeader as *mut u8, header_size);
            self.fh.read_exact(&mut buffer).or_else(|err| {
                Err(format!("Can't read vma header - {}", err))
            })?;

            stored_md5sum = head.md5sum;
            head.md5sum = [0u8; 16];

            md5ctx.consume(&buffer);
        }

        if head.magic != VMA_MAGIC {
            return Err(String::from("Not a vma file - wrong magic number."));
        }

        head.version = u32::from_be(head.version);
        head.ctime = u64::from_be(head.ctime);

        head.blob_buffer_offset = u32::from_be(head.blob_buffer_offset);
        head.blob_buffer_size = u32::from_be(head.blob_buffer_size);
        head.header_size = u32::from_be(head.header_size);

        if (head.header_size as usize) > VMA_HEADER_MAX_SIZE || (head.header_size as usize) < VMA_HEADER_MIN_SIZE {
            return Err(format!("Wrong vma header size {}", head.header_size));
        }

        if (head.blob_buffer_offset as usize) < VMA_HEADER_MIN_SIZE {
            return Err(format!("Wrong vma blob buffer offset {}", head.blob_buffer_offset));
        }

        if (head.blob_buffer_offset + head.blob_buffer_size) > head.header_size {
            return Err(format!("Wrong vma blob buffer size {}", head.blob_buffer_size));
        }

        let need = (head.header_size as usize) - VMA_HEADER_MIN_SIZE;
        let mut header_data = Vec::new();
        header_data.resize(need, 0u8);

        self.fh.read_exact(&mut header_data).or_else(|err| {
            return Err(format!("Can't read vma header data - {}", err))
        })?;

        md5ctx.consume(&header_data);

        if stored_md5sum != md5ctx.compute().0 {
            return Err(String::from("Wrong vma header chechsum"));
        }

        let mut bstart = (head.blob_buffer_offset as usize) + 1 - VMA_HEADER_MIN_SIZE;
        let bend = (head.blob_buffer_offset as usize) + (head.blob_buffer_size as usize) - VMA_HEADER_MIN_SIZE;


        eprintln!("BSTART {} BEND {}", bstart, bend);

        while (bstart + 2) <= bend {
            let size = (header_data[bstart] as usize) + (header_data[bstart+1] as usize)*256;

            let start = bstart + 2;

            if start+size > bend {
                return Err(String::from("Malformed blob store - blob size to large"));
            }

            let data = &header_data[start..start+size];

            self.blobs.insert(bstart as u32, data.to_vec()); // copy blobs
            bstart += size + 2;
        }


        for (i, dih) in head.dev_info.iter_mut().enumerate() {
            dih.devname_ptr = u32::from_be(dih.devname_ptr);
            dih.size = u64::from_be(dih.size);
            if i == 0 { continue; } // Note: dev_info[0] is never used
            if dih.size == 0 || dih.devname_ptr == 0 { continue }

            let data = self.blobs.get(&dih.devname_ptr).
                ok_or(format!("unable to lookup name for device {} at pos {}", i, dih.devname_ptr))?;

            let devname = String::from_utf8(data.to_vec()).
                or_else(|err| Err(format!("Cant decode device name - {}", err)))?;

            if devname == "vmstate" {
                self.vmstate_stream = i;
            }

            self.devinfo[i] = Some(VmaDeviceInfo { devname, size: dih.size }); 
        }

        for i in 0..VMA_MAX_CONFIGS {
            let name_idx = u32::from_be(head.config_names[i]);
            let data_idx = u32::from_be(head.config_data[i]);

            if name_idx == 0 || data_idx == 0 { continue; }
            
            let name_blob = self.blobs.get(&name_idx).
                ok_or(format!("unable to lookup config name at pos {}", name_idx))?;

            let config_name = String::from_utf8(name_blob.to_vec()).
                or_else(|err| Err(format!("Cant decode config name - {}", err)))?;

            eprintln!("CONFIG {}", config_name);

            let data_blob = self.blobs.get(&data_idx).
                ok_or(format!("unable to lookup config data at pos {}", data_idx))?;
            
            self.config_data.insert(config_name, data_blob.to_vec());
        }

        return Ok(head);
    }
}

fn main() {
    let path = Path::new("/root/vzdump-qemu-400-2018_10_09-10_52_48.vma");

    let mut vma = VmaReader::new(path).unwrap_or_else(|err| {
        eprintln!("Error {}", err);
        process::exit(-1);
    });

    let head = vma.get_header().unwrap();

    println!("LEN {}", ::std::mem::size_of::<VmaHeader>());

    println!("Magic {:?}", head.magic);
    println!("Version {}", head.version);
    println!("UUID {:?}", head.uuid);
    println!("MD5sum {:?}", head.md5sum);
   // println!("HEAD {:?}", head);
}
