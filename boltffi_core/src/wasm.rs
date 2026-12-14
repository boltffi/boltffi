/// 3: byte buffers returned from an exported callable cross unframed. A host
/// built for 2 reads the length prefix it expects and hands back four bytes of
/// header as payload, which nothing else would catch.
pub const WASM_ABI_VERSION: u32 = 3;

#[cfg(any(test, target_arch = "wasm32"))]
use std::alloc::{Layout, alloc, dealloc};
#[cfg(any(test, target_arch = "wasm32"))]
use std::mem;
#[cfg(any(test, target_arch = "wasm32"))]
use std::ptr;

#[cfg(target_arch = "wasm32")]
#[repr(C)]
pub struct WasmCallbackOutBuf {
    ptr: u32,
    len: u32,
    cap: u32,
}

#[cfg(target_arch = "wasm32")]
impl WasmCallbackOutBuf {
    pub const fn empty() -> Self {
        Self {
            ptr: 0,
            len: 0,
            cap: 0,
        }
    }

    pub unsafe fn as_slice(&self) -> &[u8] {
        if self.ptr == 0 || self.len == 0 {
            &[]
        } else {
            unsafe { core::slice::from_raw_parts(self.ptr as *const u8, self.len as usize) }
        }
    }
}

#[cfg(target_arch = "wasm32")]
impl Drop for WasmCallbackOutBuf {
    fn drop(&mut self) {
        if self.ptr != 0 && self.cap > 0 {
            boltffi_wasm_free_impl(self.ptr as *mut u8, self.cap as usize);
        }
    }
}

#[cfg(any(test, target_arch = "wasm32"))]
fn boltffi_wasm_alloc_impl(size: usize) -> *mut u8 {
    if size == 0 {
        return ptr::null_mut();
    }

    let layout = match Layout::from_size_align(size, 8) {
        Ok(layout) => layout,
        Err(_) => return ptr::null_mut(),
    };

    unsafe { alloc(layout) }
}

#[cfg(any(test, target_arch = "wasm32"))]
pub(crate) fn boltffi_wasm_free_impl(pointer: *mut u8, size: usize) {
    if pointer.is_null() || size == 0 {
        return;
    }

    let layout = match Layout::from_size_align(size, 8) {
        Ok(layout) => layout,
        Err(_) => return,
    };

    unsafe { dealloc(pointer, layout) };
}

#[cfg(any(test, target_arch = "wasm32"))]
pub(crate) fn boltffi_wasm_free_buf_impl(pointer: *mut u8, size: usize, align: usize) {
    if pointer.is_null() || size == 0 || align == 0 {
        return;
    }
    let layout = match Layout::from_size_align(size, align) {
        Ok(layout) => layout,
        Err(_) => return,
    };
    unsafe { dealloc(pointer, layout) };
}

#[cfg(any(test, target_arch = "wasm32"))]
pub(crate) unsafe fn boltffi_wasm_free_string_return_impl(pointer: *mut u8, len: usize) {
    if pointer.is_null() || len == 0 {
        return;
    }
    unsafe { drop(Vec::from_raw_parts(pointer, len, len)) };
}

#[cfg(any(test, target_arch = "wasm32"))]
fn boltffi_wasm_alloc_owned_bytes_impl(len: usize) -> *mut u8 {
    if len == 0 {
        return ptr::null_mut();
    }
    let layout = match Layout::array::<u8>(len) {
        Ok(layout) => layout,
        Err(_) => return ptr::null_mut(),
    };
    unsafe { alloc(layout) }
}

#[cfg(any(test, target_arch = "wasm32"))]
fn boltffi_wasm_realloc_impl(pointer: *mut u8, old_size: usize, new_size: usize) -> *mut u8 {
    if new_size == 0 {
        boltffi_wasm_free_impl(pointer, old_size);
        return ptr::null_mut();
    }

    if pointer.is_null() {
        return boltffi_wasm_alloc_impl(new_size);
    }

    let old_layout = match Layout::from_size_align(old_size, 8) {
        Ok(layout) => layout,
        Err(_) => return ptr::null_mut(),
    };

    unsafe { std::alloc::realloc(pointer, old_layout, new_size) }
}

#[cfg(target_arch = "wasm32")]
static mut RETURN_SLOT: [u32; 4] = [0, 0, 0, 0];

#[cfg(target_arch = "wasm32")]
#[inline(always)]
pub fn write_return_slot(ptr: u32, len: u32, cap: u32, align: u32) {
    unsafe {
        core::ptr::write_volatile(&raw mut RETURN_SLOT[0], ptr);
        core::ptr::write_volatile(&raw mut RETURN_SLOT[1], len);
        core::ptr::write_volatile(&raw mut RETURN_SLOT[2], cap);
        core::ptr::write_volatile(&raw mut RETURN_SLOT[3], align);
    }
}

#[cfg(target_arch = "wasm32")]
#[inline(always)]
pub fn write_option_f64_presence(present: bool) {
    unsafe { core::ptr::write_volatile(&raw mut RETURN_SLOT[0], u32::from(present)) }
}

#[cfg(any(test, target_arch = "wasm32"))]
struct WasmAllocGuard {
    pointer: *mut u8,
    capacity: usize,
}

#[cfg(any(test, target_arch = "wasm32"))]
impl Drop for WasmAllocGuard {
    fn drop(&mut self) {
        boltffi_wasm_free_impl(self.pointer, self.capacity);
    }
}

#[cfg(any(test, target_arch = "wasm32"))]
unsafe fn take_return_slot_vec_from_parts<T>(
    pointer: *mut u8,
    length: usize,
    capacity: usize,
    alignment: usize,
) -> Vec<T> {
    // The JS host allocates callback return-slot buffers via `boltffi_wasm_alloc`
    // (8-byte alignment, byte capacity not necessarily a multiple of `size_of::<T>()`),
    // so always release the raw buffer through `boltffi_wasm_free_impl` instead of
    // handing it to `Vec::from_raw_parts` with `Layout::array::<T>(...)`.
    let _guard = WasmAllocGuard { pointer, capacity };
    if pointer.is_null() || length == 0 {
        return Vec::new();
    }
    let elem_size = mem::size_of::<T>();
    assert!(
        elem_size > 0,
        "take_return_slot_vec does not support zero-sized types"
    );
    assert!(
        length <= capacity,
        "return slot byte length ({length}) exceeds capacity ({capacity})"
    );
    assert_eq!(
        length % elem_size,
        0,
        "return slot byte length ({length}) is not a multiple of element size ({elem_size})"
    );
    assert_eq!(
        alignment,
        mem::align_of::<T>(),
        "return slot alignment ({alignment}) does not match element alignment ({})",
        mem::align_of::<T>()
    );
    let count = length / elem_size;
    let mut result = Vec::<T>::with_capacity(count);
    unsafe {
        ptr::copy_nonoverlapping(
            pointer as *const u8,
            result.as_mut_ptr().cast::<u8>(),
            length,
        );
        result.set_len(count);
    }
    result
}

#[cfg(target_arch = "wasm32")]
pub unsafe fn take_return_slot_vec<T>() -> Vec<T> {
    let pointer = unsafe { core::ptr::read_volatile(&raw const RETURN_SLOT[0]) };
    let length = unsafe { core::ptr::read_volatile(&raw const RETURN_SLOT[1]) };
    let capacity = unsafe { core::ptr::read_volatile(&raw const RETURN_SLOT[2]) };
    let alignment = unsafe { core::ptr::read_volatile(&raw const RETURN_SLOT[3]) };
    write_return_slot(0, 0, 0, 0);
    unsafe {
        take_return_slot_vec_from_parts::<T>(
            pointer as *mut u8,
            length as usize,
            capacity as usize,
            alignment as usize,
        )
    }
}

#[cfg(target_arch = "wasm32")]
#[inline(always)]
pub fn return_slot_addr() -> u32 {
    (&raw const RETURN_SLOT) as u32
}

#[cfg(target_arch = "wasm32")]
pub unsafe fn take_packed_utf8_string(packed: u64) -> String {
    let bytes = unsafe { take_packed_bytes(packed) };
    unsafe { String::from_utf8_unchecked(bytes) }
}

#[cfg(target_arch = "wasm32")]
pub unsafe fn take_packed_bytes(packed: u64) -> Vec<u8> {
    if packed == 0 {
        return Vec::new();
    }

    let pointer = (packed as u32) as usize;
    let length = ((packed >> 32) as u32) as usize;
    unsafe { Vec::from_raw_parts(pointer as *mut u8, length, length) }
}

#[cfg(target_arch = "wasm32")]
mod exports {
    #[unsafe(no_mangle)]
    pub extern "C" fn boltffi_wasm_abi_version() -> u32 {
        super::WASM_ABI_VERSION
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn boltffi_wasm_return_slot_addr() -> u32 {
        super::return_slot_addr()
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn boltffi_wasm_alloc(size: u32) -> u32 {
        super::boltffi_wasm_alloc_impl(size as usize) as u32
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn boltffi_wasm_free(ptr: u32, size: u32) {
        super::boltffi_wasm_free_impl(ptr as *mut u8, size as usize);
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn boltffi_wasm_realloc(ptr: u32, old_size: u32, new_size: u32) -> u32 {
        super::boltffi_wasm_realloc_impl(ptr as *mut u8, old_size as usize, new_size as usize)
            as u32
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn boltffi_wasm_free_string_return(ptr: u32, len: u32) {
        unsafe { super::boltffi_wasm_free_string_return_impl(ptr as *mut u8, len as usize) };
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn boltffi_wasm_alloc_owned_bytes(len: u32) -> u32 {
        super::boltffi_wasm_alloc_owned_bytes_impl(len as usize) as u32
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn boltffi_wasm_free_buf(ptr: u32, size: u32, align: u32) {
        super::boltffi_wasm_free_buf_impl(ptr as *mut u8, size as usize, align as usize);
    }
}

#[cfg(test)]
mod tests {
    use std::ptr::{self, NonNull};

    use super::{
        WASM_ABI_VERSION, boltffi_wasm_alloc_impl, boltffi_wasm_alloc_owned_bytes_impl,
        boltffi_wasm_free_buf_impl, boltffi_wasm_free_impl, boltffi_wasm_free_string_return_impl,
        boltffi_wasm_realloc_impl, take_return_slot_vec_from_parts,
    };

    #[test]
    fn wasm_abi_version_is_stable() {
        assert_eq!(WASM_ABI_VERSION, 3);
    }

    #[test]
    fn alloc_zero_returns_zero_pointer() {
        assert!(boltffi_wasm_alloc_impl(0).is_null());
    }

    #[test]
    fn alloc_non_zero_returns_pointer_and_free_accepts_it() {
        let pointer = boltffi_wasm_alloc_impl(16);
        assert!(!pointer.is_null());
        boltffi_wasm_free_impl(pointer, 16);
    }

    #[test]
    fn realloc_from_null_matches_alloc_behavior() {
        let pointer = boltffi_wasm_realloc_impl(ptr::null_mut(), 0, 24);
        assert!(!pointer.is_null());
        boltffi_wasm_free_impl(pointer, 24);
    }

    #[test]
    fn realloc_growth_preserves_prefix_bytes() {
        let old_size = 32usize;
        let new_size = 96usize;
        let old_pointer = boltffi_wasm_alloc_impl(old_size);
        assert!(!old_pointer.is_null());

        let expected_prefix = (0..old_size)
            .map(|index| ((index * 7 + 3) % 256) as u8)
            .collect::<Vec<_>>();

        unsafe {
            std::slice::from_raw_parts_mut(old_pointer, old_size).copy_from_slice(&expected_prefix);
        }

        let new_pointer = boltffi_wasm_realloc_impl(old_pointer, old_size, new_size);
        assert!(!new_pointer.is_null());

        let actual_prefix = unsafe { std::slice::from_raw_parts(new_pointer, old_size) }.to_vec();
        assert_eq!(actual_prefix, expected_prefix);

        boltffi_wasm_free_impl(new_pointer, new_size);
    }

    #[test]
    fn realloc_to_zero_returns_null_pointer() {
        let pointer = boltffi_wasm_alloc_impl(64);
        assert!(!pointer.is_null());

        let reallocated = boltffi_wasm_realloc_impl(pointer, 64, 0);
        assert!(reallocated.is_null());
    }

    #[test]
    fn free_ignores_zero_inputs() {
        boltffi_wasm_free_impl(ptr::null_mut(), 32);
        boltffi_wasm_free_impl(NonNull::dangling().as_ptr(), 0);
    }

    #[test]
    fn free_buf_releases_with_explicit_alignment() {
        let pointer = boltffi_wasm_alloc_impl(64);
        assert!(!pointer.is_null());
        boltffi_wasm_free_buf_impl(pointer, 64, 8);
    }

    #[test]
    fn free_string_return_releases_owned_buffer() {
        let text = "boltffi";
        let bytes = text.as_bytes().to_vec().into_boxed_slice();
        let len = bytes.len();
        let pointer = Box::into_raw(bytes).cast::<u8>();
        unsafe { boltffi_wasm_free_string_return_impl(pointer, len) };
    }

    #[test]
    fn owned_byte_allocation_matches_string_return_release() {
        let len = 16;
        let pointer = boltffi_wasm_alloc_owned_bytes_impl(len);
        assert!(!pointer.is_null());
        unsafe { core::ptr::write_bytes(pointer, 0, len) };
        unsafe { boltffi_wasm_free_string_return_impl(pointer, len) };
    }

    #[test]
    fn take_return_slot_vec_round_trips_primitive_and_non_multiple_record_capacity() {
        #[repr(C)]
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        struct Point3 {
            x: i32,
            y: i32,
            z: i32,
        }

        // Mirrors JS `allocWriter(count * 12)` which allocates a 64-byte buffer
        // with 8-byte alignment even though `size_of::<Point3>() == 12` and
        // `align_of::<Point3>() == 4`.
        let expected = [Point3 { x: 1, y: 2, z: 3 }, Point3 { x: -4, y: 5, z: 6 }];
        let byte_len = std::mem::size_of_val(&expected);
        let capacity = 64usize;
        let pointer = boltffi_wasm_alloc_impl(capacity);
        assert!(!pointer.is_null());
        unsafe {
            ptr::copy_nonoverlapping(expected.as_ptr().cast::<u8>(), pointer, byte_len);
        }

        let actual = unsafe {
            take_return_slot_vec_from_parts::<Point3>(
                pointer,
                byte_len,
                capacity,
                std::mem::align_of::<Point3>(),
            )
        };
        assert_eq!(actual, expected);
    }

    #[test]
    fn take_return_slot_vec_frees_non_null_empty_buffer() {
        let capacity = 64usize;
        let pointer = boltffi_wasm_alloc_impl(capacity);
        assert!(!pointer.is_null());

        let actual = unsafe {
            take_return_slot_vec_from_parts::<i32>(
                pointer,
                0,
                capacity,
                std::mem::align_of::<i32>(),
            )
        };
        assert!(actual.is_empty());
    }

    #[test]
    #[should_panic(expected = "not a multiple of element size")]
    fn take_return_slot_vec_rejects_unaligned_byte_length() {
        let capacity = 16usize;
        let pointer = boltffi_wasm_alloc_impl(capacity);
        assert!(!pointer.is_null());
        let _ = unsafe {
            take_return_slot_vec_from_parts::<i32>(
                pointer,
                6,
                capacity,
                std::mem::align_of::<i32>(),
            )
        };
    }

    #[test]
    #[should_panic(expected = "exceeds capacity")]
    fn take_return_slot_vec_rejects_length_exceeding_capacity() {
        let capacity = 8usize;
        let pointer = boltffi_wasm_alloc_impl(capacity);
        assert!(!pointer.is_null());
        let _ = unsafe {
            take_return_slot_vec_from_parts::<i32>(
                pointer,
                12,
                capacity,
                std::mem::align_of::<i32>(),
            )
        };
    }

    #[test]
    #[should_panic(expected = "does not match element alignment")]
    fn take_return_slot_vec_rejects_mismatched_alignment() {
        let capacity = 8usize;
        let pointer = boltffi_wasm_alloc_impl(capacity);
        assert!(!pointer.is_null());
        let _ = unsafe { take_return_slot_vec_from_parts::<i32>(pointer, 8, capacity, 1) };
    }
}
