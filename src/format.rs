use failure::Error;

pub const VMA_HEADER_MIN_SIZE: usize = 4096*3; // sizeof(VmaHeader)
pub const VMA_HEADER_MAX_SIZE: usize = 4096*1024; // fixme:??

pub const VMA_MAGIC: [u8; 4] = *b"VMA\0";
pub const VMA_EXTENT_MAGIC: [u8; 4] = *b"VMAE";

pub const VMA_BLOCK_BITS: usize = 12;
pub const VMA_BLOCK_SIZE: usize = (1<<VMA_BLOCK_BITS);
pub const VMA_CLUSTER_BITS: usize = (VMA_BLOCK_BITS+4);
pub const VMA_CLUSTER_SIZE: usize = (1<<VMA_CLUSTER_BITS);

pub const VMA_EXTENT_HEADER_SIZE: usize = 512;
pub const VMA_BLOCKS_PER_EXTENT: usize = 59;
pub const VMA_MAX_EXTENT_SIZE: usize = (VMA_EXTENT_HEADER_SIZE+VMA_CLUSTER_SIZE*VMA_BLOCKS_PER_EXTENT);

pub const VMA_MAX_CONFIGS: usize = 256;

#[repr(C)]
pub struct VmaDeviceInfoHeader {
    pub devname_ptr: u32, // offset into blob_buffer table
    reserved0: u32,
    pub size: u64, // device size in bytes
    reserved1: u64,
    reserved2: u64,
}

#[repr(C)]
pub struct VmaHeader {
    pub magic: [u8; 4],
    pub version: u32,
    pub uuid: [u8; 16],
    pub ctime: i64,
    pub md5sum: [u8; 16],

    pub blob_buffer_offset: u32,
    pub blob_buffer_size: u32,
    pub header_size: u32,

    reserved: [u8; 1984],

    pub config_names: [u32; VMA_MAX_CONFIGS], /* offset into blob_buffer table */
    pub config_data: [u32; VMA_MAX_CONFIGS],  /* offset into blob_buffer table */

    reserved1: u32,
    pub dev_info: [VmaDeviceInfoHeader; 256],
}

#[repr(C)]
pub struct VmaExtentHeader {
    pub magic: [u8; 4],
    reserved1: u16,
    pub block_count: u16,
    pub uuid: [u8; 16],
    pub md5sum: [u8;16],
    pub blockinfo: [u64; VMA_BLOCKS_PER_EXTENT],
}

// Crate-private helper functions:

pub (crate) fn map_vma_header(buffer: &mut [u8]) -> Result<&mut VmaHeader, Error> {
    if buffer.len() < ::std::mem::size_of::<VmaHeader>() {
        bail!("unable to map VmaHeader - buffer too small");
    }
    return Ok(unsafe { &mut * (buffer.as_ptr() as *mut VmaHeader) });
}

pub (crate) fn map_vma_extent_header(buffer: &mut [u8]) -> Result<&mut VmaExtentHeader, Error> {
    if buffer.len() < ::std::mem::size_of::<VmaExtentHeader>() {
        bail!("unable to map VmaExtentHeader - buffer too small");
    }
    return Ok(unsafe { &mut * (buffer.as_ptr() as *mut VmaExtentHeader) });
}
