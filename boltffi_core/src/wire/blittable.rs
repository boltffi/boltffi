use crate::wire::constants::VEC_COUNT_SIZE;

pub unsafe trait Blittable: Copy + Sized {
    #[inline]
    fn encode_slice(slice: &[Self], buf: &mut [u8]) -> usize {
        let count = u32::try_from(slice.len()).expect("slice length exceeds u32::MAX");
        let byte_count = std::mem::size_of_val(slice);
        let required_len = VEC_COUNT_SIZE
            .checked_add(byte_count)
            .expect("slice wire size overflow");
        assert!(
            buf.len() >= required_len,
            "buffer too small for Blittable::encode_slice: need {required_len}, got {}",
            buf.len()
        );
        buf[..VEC_COUNT_SIZE].copy_from_slice(&count.to_le_bytes());

        if slice.is_empty() {
            return VEC_COUNT_SIZE;
        }

        unsafe {
            std::ptr::copy_nonoverlapping(
                slice.as_ptr() as *const u8,
                buf.as_mut_ptr().add(VEC_COUNT_SIZE),
                byte_count,
            );
        }
        required_len
    }

    #[inline]
    fn slice_wire_size(slice: &[Self]) -> usize {
        VEC_COUNT_SIZE + std::mem::size_of_val(slice)
    }

    #[inline]
    fn decode_slice(buf: &[u8]) -> Option<Vec<Self>> {
        if buf.len() < VEC_COUNT_SIZE {
            return None;
        }

        let count = u32::from_le_bytes([buf[0], buf[1], buf[2], buf[3]]) as usize;
        if count == 0 {
            return Some(Vec::new());
        }

        let element_size = std::mem::size_of::<Self>();
        if element_size == 0 {
            return None;
        }
        let byte_count = count.checked_mul(element_size)?;
        let required_len = VEC_COUNT_SIZE.checked_add(byte_count)?;
        if buf.len() < required_len {
            return None;
        }

        let mut result = Vec::<Self>::with_capacity(count);
        unsafe {
            std::ptr::copy_nonoverlapping(
                buf.as_ptr().add(VEC_COUNT_SIZE),
                result.as_mut_ptr() as *mut u8,
                byte_count,
            );
            result.set_len(count);
        }
        Some(result)
    }

    #[inline]
    fn encode_value(value: &Self, buf: &mut [u8]) -> usize {
        let size = std::mem::size_of::<Self>();
        assert!(
            buf.len() >= size,
            "buffer too small for Blittable::encode_value: need {size}, got {}",
            buf.len()
        );
        unsafe {
            std::ptr::copy_nonoverlapping(
                value as *const Self as *const u8,
                buf.as_mut_ptr(),
                size,
            );
        }
        size
    }

    #[inline]
    fn decode_value(buf: &[u8]) -> Option<Self> {
        if buf.len() < std::mem::size_of::<Self>() {
            return None;
        }
        Some(unsafe { std::ptr::read_unaligned(buf.as_ptr() as *const Self) })
    }
}

macro_rules! impl_blittable_primitives {
    ($($primitive:ty),* $(,)?) => {
        $(
            unsafe impl Blittable for $primitive {}
        )*
    };
}

impl_blittable_primitives!(i8, i16, i32, i64, u8, u16, u32, u64, f32, f64);
