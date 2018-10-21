#[macro_use] extern crate failure;
use failure::Error;

use std::process;
use std::path::Path;

//extern crate proxmox_common;
extern crate proxmox_backup;

use proxmox_backup::file::VmaReader;


fn run() -> Result<(), Error> {
    let path = Path::new("/root/vzdump-qemu-400-2018_10_09-10_52_48.vma");

    let mut vma = VmaReader::new_from_path(path)?;

    //VmaReader::default_callback)?;

    //vma.read_header()?;

    println!("Version {}", vma.version);
    println!("UUID {:?}", vma.uuid);

    vma.print_content();
    vma.restore(|reader, dev_id, offset, buffer| {
        eprintln!("Test callback: {} offset {} len {}", dev_id, offset, buffer.len());

        println!("INSIDE Callback");
        Ok(())
    })?;

    Ok(())
}

fn main() {

    if let Err(err) = run() {
        eprintln!("Error {}", err);
        process::exit(-1);
    };

}
