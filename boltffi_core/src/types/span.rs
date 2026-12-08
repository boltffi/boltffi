use crate::crossing::{Rejected, present};

/// Elements foreign code lends to Rust for one call: a pointer to the first
/// and how many there are.
#[repr(C)]
#[derive(Debug)]
pub struct FfiSpan<Element = u8> {
    pub ptr: *const Element,
    pub len: usize,
}

/// Elements foreign code lends to Rust for one call, which Rust may write in
/// place.
#[repr(C)]
#[derive(Debug)]
pub struct FfiSpanMut<Element = u8> {
    pub ptr: *mut Element,
    pub len: usize,
}

impl<Element> FfiSpan<Element> {
    pub const fn empty() -> Self {
        Self {
            ptr: core::ptr::null(),
            len: 0,
        }
    }

    pub fn of(elements: &[Element]) -> Self {
        Self {
            ptr: elements.as_ptr(),
            len: elements.len(),
        }
    }

    /// This span, unless it is a null pointer that claims elements.
    pub fn checked(self) -> Result<Self, Rejected> {
        present(
            (self.len == 0 || !self.ptr.is_null()).then_some(self),
            Rejected::NullPointer,
        )
    }

    /// # Safety
    ///
    /// A span that claims elements must point at that many readable ones
    /// that outlive the returned slice.
    pub unsafe fn as_slice(&self) -> &[Element] {
        match self.len {
            0 => &[],
            len => unsafe { core::slice::from_raw_parts(self.ptr, len) },
        }
    }

    /// The elements foreign code lent, rejecting a null pointer that claims
    /// elements.
    ///
    /// # Safety
    ///
    /// As [`Self::as_slice`].
    pub unsafe fn lent(&self) -> Result<&[Element], Rejected> {
        self.checked().map(|_| unsafe { self.as_slice() })
    }
}

impl<Element> FfiSpanMut<Element> {
    pub const fn empty() -> Self {
        Self {
            ptr: core::ptr::null_mut(),
            len: 0,
        }
    }

    pub fn of(elements: &mut [Element]) -> Self {
        Self {
            ptr: elements.as_mut_ptr(),
            len: elements.len(),
        }
    }

    /// This span, unless it is a null pointer that claims elements.
    pub fn checked(self) -> Result<Self, Rejected> {
        present(
            (self.len == 0 || !self.ptr.is_null()).then_some(self),
            Rejected::NullPointer,
        )
    }

    /// # Safety
    ///
    /// A span that claims elements must point at that many writable ones,
    /// borrowed by nothing else, that outlive the returned slice.
    pub unsafe fn as_mut_slice(&mut self) -> &mut [Element] {
        match self.len {
            0 => &mut [],
            len => unsafe { core::slice::from_raw_parts_mut(self.ptr, len) },
        }
    }
}

impl<Element> Clone for FfiSpan<Element> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<Element> Copy for FfiSpan<Element> {}

impl<Element> Clone for FfiSpanMut<Element> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<Element> Copy for FfiSpanMut<Element> {}

impl<Element> Default for FfiSpan<Element> {
    fn default() -> Self {
        Self::empty()
    }
}

impl<Element> Default for FfiSpanMut<Element> {
    fn default() -> Self {
        Self::empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_empty_span_lends_no_elements() {
        let span = FfiSpan::<u8>::empty();

        assert_eq!(unsafe { span.lent() }.unwrap(), &[]);
    }

    #[test]
    fn a_span_counts_elements_not_bytes() {
        let readings = [3_u32, 5, 8];
        let span = FfiSpan::of(&readings);

        assert_eq!(span.len, 3);
        assert_eq!(unsafe { span.lent() }.unwrap(), &readings);
    }

    #[test]
    fn a_null_span_that_claims_elements_is_rejected() {
        let span = FfiSpan::<u64> {
            ptr: core::ptr::null(),
            len: 2,
        };

        assert!(matches!(unsafe { span.lent() }, Err(Rejected::NullPointer)));
    }
}
