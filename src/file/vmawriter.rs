use failure::Error;

use std::io::prelude::*;
use std::fs::OpenOptions;
use std::ptr;

use std::path::Path;
use std::collections::HashMap;
use md5;
use uuid::Uuid;

use std::time::SystemTime;

use super::vma_format_definition::*;

struct VmaHeaderBlobBuffer {
    buffer: Vec<u8>,
}

impl VmaHeaderBlobBuffer {

    fn new() -> Self {
        VmaHeaderBlobBuffer { buffer: Vec::with_capacity(512) }
    }

    fn allocate_header_blob(&mut self, data: &[u8], add_null: bool) -> usize {

        if self.buffer.len() == 0 { self.buffer.push(0u8) } // start with 0 byte

        let start = self.buffer.len();

        self.buffer.push((data.len() & 0xff) as u8);
        self.buffer.push(((data.len() & 0xff00) >> 8) as u8);
        self.buffer.extend(data);

        if add_null { self.buffer.push(0u8); }

        start
    }

    fn as_bytes(&mut self) -> &[u8] { &self.buffer }
}

struct VmaExtentBuffer {
    uuid: [u8; 16],
    buffer: Vec<u8>,
    extent_start: usize,
    pos: usize,
    cluster_count: usize,
}

impl VmaExtentBuffer {

    fn map_head(buffer: &mut [u8]) -> Result<&mut VmaExtentHeader, Error> {
        if buffer.len() < ::std::mem::size_of::<VmaExtentHeader>() {
            bail!("unable to map VmaExtentHeader - buffer too small");
        }
        return Ok(unsafe { &mut * (buffer.as_ptr() as *mut VmaExtentHeader) });
    }

    fn new(uuid: [u8; 16]) -> Self {
        VmaExtentBuffer {
            buffer: vec![0u8; VMA_MAX_EXTENT_SIZE*2],
            uuid: uuid,
            extent_start: 0,
            pos: 0,
            cluster_count: 0,
        }
    }

    fn init_extent(&mut self) -> Result<(), Error> {

        if self.pos >= VMA_MAX_EXTENT_SIZE { // make sure we have enough space
            bail!("unable to init vma extent - buffer too small");
        }

        self.extent_start = self.pos;

        let head = VmaExtentBuffer::map_head(&mut self.buffer[self.extent_start..])?;
        head.magic = VMA_EXTENT_MAGIC;
        head.uuid = self.uuid;
        head.block_count = 0;
        head.md5sum = [0u8; 16];

        for info in head.blockinfo.iter_mut() { *info = 0u64 };
        self.pos += VMA_EXTENT_HEADER_SIZE;

        Ok(())
    }

    fn finalize_extent(&mut self) -> Result<(), Error> {
        let extent = &mut self.buffer[self.extent_start..self.pos];
        let block_count = (extent.len() - VMA_EXTENT_HEADER_SIZE) / VMA_BLOCK_SIZE;
        let md5sum = md5::compute(&extent).0;
        let head = VmaExtentBuffer::map_head(extent)?;
        head.block_count = u16::to_be(block_count as u16);
        head.md5sum = md5sum;

        self.extent_start = self.pos;

        Ok(())
    }

    fn add_cluster(&mut self, dev_id: usize, cluster_num: usize, cdata: &[u8], mask: u16) -> Result<(usize, usize), Error> {

        if cdata.len() != VMA_CLUSTER_SIZE {
            bail!("detected unexpected vma cluster size ({} != {})", cdata.len(), VMA_CLUSTER_SIZE);
        }

        if self.cluster_count == 0 {
            self.init_extent()?;
        }

        if self.cluster_count >= VMA_BLOCKS_PER_EXTENT {
            bail!("too many clusters inside vma extent - internal error");
        }

        let mut zero_bytes = 0;

        for i in 0..16 {
            if ((1 << i) & mask) != 0 {
                let src = cdata.as_ptr();
                let dst = self.buffer.as_mut_ptr();
                unsafe { ptr::copy(src.add(i*VMA_BLOCK_SIZE), dst.add(self.pos), VMA_BLOCK_SIZE); }
                self.pos += VMA_BLOCK_SIZE;
            } else {
                zero_bytes += VMA_BLOCK_SIZE;
            }
        }

        let head = VmaExtentBuffer::map_head(&mut self.buffer[self.extent_start..])?;

        head.blockinfo[self.cluster_count] = u64::to_be(
            ((mask as u64) << (32+16)) |
            ((dev_id as u64) << 32) |
            (cluster_num as u64 & 0xffff_ffff));

        self.cluster_count += 1;

        Ok((self.cluster_count, zero_bytes))
    }

    fn flush_buffer(&mut self, fh: &mut Box<Write>, force: bool) -> Result<(), Error> {
        self.finalize_extent()?;
        if force || (self.pos > (VMA_MAX_EXTENT_SIZE/2)) { // avoid writing small blocks
            fh.write_all(&self.buffer[0..self.pos])?;
            self.cluster_count = 0;
            self.pos = 0;
        } else {
            self.cluster_count = 0;
        }
        Ok(())
    }
}

struct VmaDeviceInfo {
    size: usize, // device size in bytes
    devname: String,
    clusters_written: usize,
    zero_bytes: usize,
    finished: bool,
}

enum VmaWriterState {
    Configure,
    Write,
    Done,
}

pub struct VmaWriter {
    fh: Box<Write>,
    device_info: Vec<Option<VmaDeviceInfo>>,
    vmstate_stream: usize,
    config_data: HashMap<String, Vec<u8>>,
    ctime: i64,
    state: VmaWriterState,
    extent_buffer: VmaExtentBuffer,
}

impl VmaWriter {

    fn map_head(buffer: &mut [u8]) -> Result<&mut VmaHeader, Error> {
        if buffer.len() < ::std::mem::size_of::<VmaHeader>() {
            bail!("unable to map VmaHeader - buffer too small");
        }
        return Ok(unsafe { &mut * (buffer.as_ptr() as *mut VmaHeader) });
    }

    pub fn new_from_path(path: &Path) -> Result<VmaWriter, Error> {

        let fh = OpenOptions::new().write(true).create_new(true).open(path)?;

        VmaWriter::new(Box::new(fh))
    }

    pub fn new(fh: Box<Write>) -> Result<VmaWriter, Error> {

        let mut device_info = Vec::new();
        for _ in 0..256 { device_info.push(None) }

        let ctime = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH)?.as_secs() as i64;

        let uuid = Uuid::new_v4();

        let res = VmaWriter {
            fh, ctime, device_info,
            config_data: HashMap::new(),
            vmstate_stream: 0,
            state: VmaWriterState::Configure,
            extent_buffer: VmaExtentBuffer::new(*uuid.as_bytes()),
        };

        Ok(res)
    }

    pub fn add_config(&mut self, name: String, data: Vec<u8>) {
         self.config_data.insert(name, data);
    }

    pub fn close_stream(&mut self, dev_id: usize) -> Result<(), Error> {

        match self.state {
            VmaWriterState::Write => { /* OK */ }
            _ => {  bail!("vma_writer_close_stream: detected wrong state"); }
        }

        match self.device_info.get_mut(dev_id) {
            None => { bail!("vma_writer_close_stream: got invalid dev_id '{}'", dev_id); },
            Some(None) => { bail!("vma_writer_close_stream: no such dev_id '{}'", dev_id); },
            Some(Some(info)) => { info.finished = true; }
        }
        Ok(())
    }

    pub fn register_stream(&mut self, name: String, size: usize) -> Result<usize, Error> {

        match self.state {
            VmaWriterState::Configure => { /* OK */ },
            _ => { bail!("vma_writer_register_stream: header already written"); }
        }

        /* we can have dev_ids form 1 to 254 (0 reserved)
         * 255(-1) reseverd for safety
         */

        for i in 1..255 {
            if let Some(_) = self.device_info[i] { continue; }
            if name == "vmstate" { self.vmstate_stream = i; }
            self.device_info[i] = Some(VmaDeviceInfo {
                size,
                devname: name,
                clusters_written: 0,
                zero_bytes: 0,
                finished: false,
            });
            return Ok(i);
        }

        bail!("vma_writer_register_stream: no more free dev_id");
    }

    fn write_header(&mut self) ->  Result<(), Error> {

        match self.state {
            VmaWriterState::Configure => {
                self.state = VmaWriterState::Write;
            }
            _ => {  bail!("vma_writer_write_header: detected wrong writer state - header already written"); }
        }

        eprintln!("VMA write_header");


        let mut buffer = vec![0u8; VMA_HEADER_MIN_SIZE];
        let mut blobs = VmaHeaderBlobBuffer::new();

        {
            let head = VmaWriter::map_head(&mut buffer)?;

            head.magic = VMA_MAGIC;
            head.uuid = self.extent_buffer.uuid;
            head.version = u32::to_be(1u32);
            head.ctime = i64::to_be(self.ctime);


            let mut i = 0;
            for (name, cdata) in self.config_data.iter_mut() {
                head.config_names[i] = u32::to_be(blobs.allocate_header_blob(name.as_bytes(), true) as u32);
                head.config_data[i] = u32::to_be(blobs.allocate_header_blob(&cdata, false) as u32);
                i += 1;
            }

            for i in 1..255 {
                if let Some(ref info) = self.device_info[i] {
                    head.dev_info[i].devname_ptr =
                        u32::to_be(blobs.allocate_header_blob(info.devname.as_bytes(), true) as u32);
                    head.dev_info[i].size = u64::to_be(info.size as u64);
                }
            }
        }

        let blob_buffer_offset = buffer.len();

        let blob_buffer = blobs.as_bytes();

        let blob_buffer_size = blob_buffer.len();

        buffer.extend(blob_buffer);

        // round header size to multiples of 4096
        let buffer_len = buffer.len();
        if buffer_len % 4096 != 0 {
            buffer.resize(4096*((buffer_len + 4096 - 1)/4096), 0u8);
        }

        { // limit borrow
            let header_size = buffer.len();

            let head = VmaWriter::map_head(&mut buffer)?;

            head.blob_buffer_offset = u32::to_be(blob_buffer_offset as u32);
            head.blob_buffer_size = u32::to_be(blob_buffer_size as u32);

            head.header_size = u32::to_be(header_size as u32);
        }

        
        { // finally compute md5sum
            let md5sum = md5::compute(&buffer).0;
            let head = VmaWriter::map_head(&mut buffer)?;
            head.md5sum = md5sum;
        }

        self.fh.write_all(&buffer)?;

        Ok(())
    }

    /* Note: qemu has a very fast implementation of  buffer_is_zero(), so
     * we compute that inside qemu and pass results as parameter 'mask' */
    pub fn write_data(&mut self, dev_id: usize, cluster_num: usize, cdata: &[u8], mask: u16) -> Result<(), Error> {

        match self.state {
            VmaWriterState::Configure => { self.write_header()?; },
            VmaWriterState::Write => { /* OK */ },
            VmaWriterState::Done => {  bail!("vma_writer_write_data: detected wrong writer state 'Done'"); }
        }

        match self.device_info.get_mut(dev_id) {
            None => { bail!("vma_writer_write_data: got invalid dev_id '{}'", dev_id); },
            Some(None) => { bail!("vma_writer_write_data: no such dev_id '{}'", dev_id); },
            Some(Some(info)) => {
                if dev_id == self.vmstate_stream {
                    if cluster_num != info.clusters_written {
                        bail!("vma_writer_write_data: detected non sequential vmstate write");
                    }

                } else if ((cluster_num + 1)*VMA_CLUSTER_SIZE) > info.size {
                    bail!("vma_writer_write_data: cluster number for dev_id {} too big ({})", dev_id, cluster_num);
                }
                if info.finished {
                    bail!("vma_writer_write_data: dev_id '{}' stream already closed", dev_id);
                }

                info.clusters_written += 1;
            }
        }

        eprintln!("VMA write_data  {} {}", dev_id, cluster_num);

        let (cluster_count, zero_bytes) = self.extent_buffer.add_cluster(dev_id, cluster_num, cdata, mask)?;

        if let Some(ref mut info) = self.device_info[dev_id] {
            info.zero_bytes += zero_bytes;
        }

        if cluster_count >= VMA_BLOCKS_PER_EXTENT {
            self.extent_buffer.flush_buffer(&mut self.fh, false)?;
        }

        Ok(())
    }

    pub fn finalize(&mut self) -> Result<(), Error> {
        match self.state {
            VmaWriterState::Done => { return Ok(()); },
            VmaWriterState::Write => { self.state = VmaWriterState::Done; },
            VmaWriterState::Configure => {
                bail!("vma_writer_finalize: detected wrong writer state ('Configure')");
            }
        }

        self.extent_buffer.flush_buffer(&mut self.fh, true)?;

        for i in 1..255 {
            if let Some(ref info) = self.device_info[i] {
                if !info.finished {
                    bail!("vma_writer_finalize: detected open stream '{}'", info.devname);
                }
                let written = info.clusters_written * VMA_CLUSTER_SIZE;
                if written < info.size {
                    bail!("vma_writer_finalize: detected incomplete stream '{}' ({} < {})",
                          info.devname, written, info.size);
                } else if written > info.size {
                    bail!("vma_writer_finalize: detected oversized stream '{}' ({} > {})",
                          info.devname, written, info.size);
                }
            }
        }
        Ok(())
    }
}
