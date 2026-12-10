//! How bytes cross between the module and its host. Every message is a buffer of exactly its
//! length in the module's memory, named by a pointer and a length; a function that hands one
//! back packs the two into one `u64`, the pointer in the high half. Whoever receives a buffer
//! owns it: the plugin frees the calls it gets, and the host frees the answers it gets by
//! calling `otake_free`.
//!
//! [`export!`](crate::export) and [`host`](crate::host) are the only users.

/// A new buffer of `len` bytes, owned by whoever asked.
pub fn alloc(len: u32) -> u32 {
    let buffer = vec![0u8; len as usize].into_boxed_slice();
    Box::into_raw(buffer).cast::<u8>() as usize as u32
}

/// Takes back a buffer that [`alloc`] or [`give`] handed out.
///
/// # Safety
///
/// `ptr` and `len` name a buffer from [`alloc`] or [`give`] that nobody took back yet.
pub unsafe fn take(ptr: u32, len: u32) -> Vec<u8> {
    let slice = core::ptr::slice_from_raw_parts_mut(ptr as usize as *mut u8, len as usize);
    // SAFETY: by the contract above this is a live boxed slice of exactly `len` bytes.
    unsafe { Box::from_raw(slice) }.into_vec()
}

/// Hands a buffer to the other side: its pointer and length in one number.
pub fn give(bytes: Vec<u8>) -> u64 {
    let buffer = bytes.into_boxed_slice();
    let len = buffer.len() as u64;
    let ptr = Box::into_raw(buffer).cast::<u8>() as usize as u64;
    (ptr << 32) | len
}
