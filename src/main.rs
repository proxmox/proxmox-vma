#![feature(const_int_ops)]

use std::io;
use std::io::prelude::*;
use std::process;
use std::fs::File;
use std::slice;

use std::path::Path;

//const VMA_MAGIC : u32 = u32::to_be(0x00);
const VMA_MAGIC : u32 = u32::to_be(((b'V' as u32)<<24)|((b'M' as u32)<<16)|((b'A' as u32)<<8)|0x00);

#[derive(Debug)]
pub struct VmaReader {
    fh: File,
    test: u32,
}

#[derive(Debug)]
struct VmaHeader {
    magic: u32,
    version: u32,
//    uuid: [u8; 16],
//    ctime: u64,
//    md5sum: [u8; 16],
}

impl VmaReader {
    fn new(path: &Path) -> Result<VmaReader, String> {
        eprintln!("read_vma from {:?}", path);

        let fh = File::open(path).or_else(|err| Err(err.to_string()) )?;
             
        Ok(VmaReader { fh, test: 1 })
    }

    fn get_header(&mut self) -> VmaHeader {
        eprintln!("enter get_header");

        self.fh.seek(io::SeekFrom::Start(0));
 
        let header_size = ::std::mem::size_of::<VmaHeader>();

        eprintln!("LEN {}", header_size);

        unsafe {
            //let mut test = header.as_mut_ptr();
            
            //let mut s = ::std::mem::uninitialized::<VmaHeader>();
            let mut s : VmaHeader = ::std::mem::uninitialized();
  
            //let mut buffer = slice::from_raw_parts_mut(&mut s as *mut VmaHeader as *mut u8, header_size);
            let mut buffer = slice::from_raw_parts_mut(&mut s as *mut VmaHeader as *mut u8, header_size);
            self.fh.read_exact(&mut buffer);

            eprintln!("BUF: {:?}", buffer);
            return s;
           
        }

        panic!("STOP HERE");
    }
}

fn main() {
    println!("Hello, world!");

    let path = Path::new("/root/vzdump-qemu-400-2018_10_09-10_52_48.vma");

    let mut vma = VmaReader::new(path).unwrap_or_else(|err| {
        eprintln!("Error {}", err);
        process::exit(-1);
    });

    println!("GOT {:?}", vma);

    let head = vma.get_header();
    
    println!("Magic {:X}", u32::from_be(head.magic));
    println!("Version {}", u32::from_be(head.version));
    println!("HEAD {:?}", head);
}
