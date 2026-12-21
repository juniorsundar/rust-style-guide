use std::marker::PhantomData;

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct ByteSpan<'a> {
    ptr: *const u8,
    len: usize,
    _lifetime: PhantomData<&'a [u8]>,
}

impl<'a> ByteSpan<'a> {
    #[must_use]
    pub fn from_slice(bytes: &'a [u8]) -> Self {
        Self {
            ptr: bytes.as_ptr(),
            len: bytes.len(),
            _lifetime: PhantomData,
        }
    }

    #[must_use]
    pub fn as_slice(&self) -> &'a [u8] {
        #[expect(unsafe_code, reason = "FFI span wrapper borrows bytes for lifetime 'a")]
        // SAFETY: `self.ptr` and `self.len` came from a valid `&'a [u8]` slice
        // whose lifetime is tied to `self` via `PhantomData<&'a [u8]>`.
        unsafe {
            std::slice::from_raw_parts(self.ptr, self.len)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_byte_span() {
        let data = b"rust";
        let span = ByteSpan::from_slice(data);
        assert_eq!(span.as_slice(), b"rust");
    }
}
