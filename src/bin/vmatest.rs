extern crate failure;
use failure::Error;

use std::process;
use std::path::Path;

//extern crate proxmox_common;
extern crate proxmox_backup;

use proxmox_backup::file::{VmaReader, VmaWriter};

fn run2() -> Result<(), Error> {

    let filename = "testbackupfile.vma";

    if let Err(_) = std::fs::remove_file(filename) {}; // ignore errors

    let path = Path::new(filename);

    let vma = VmaWriter::new_from_path(path)?;

    Ok(())
}

fn run() -> Result<(), Error> {
    let path = Path::new("/root/vzdump-qemu-400-2018_10_09-10_52_48.vma");

    let mut vma = VmaReader::new_from_path(path)?;

    //VmaReader::default_callback)?;

    //vma.read_header()?;

    println!("Version {}", vma.version);
    println!("UUID {:?}", vma.uuid);

    vma.print_content();
    vma.restore(|_reader, dev_id, offset, buffer| {
        eprintln!("Test callback: {} offset {} len {}", dev_id, offset, buffer.len());
        Ok(())
    })?;

    Ok(())
}

fn main() {

    if let Err(err) = run2() {
        eprintln!("Error {}", err);
        process::exit(-1);
    };

}
