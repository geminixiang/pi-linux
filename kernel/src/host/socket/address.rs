use crate::abi::*;

// Use initialized, aligned storage rather than reading Rust struct padding.
const WORDS: usize = std::mem::size_of::<libc::sockaddr_storage>() / 8;
const _: () = assert!(std::mem::align_of::<libc::sockaddr_storage>() <= 8);
pub(crate) struct Address([u64; WORDS], libc::socklen_t);

impl Address {
    pub(crate) fn empty() -> Self {
        Self([0; WORDS], (8 * WORDS) as _)
    }

    fn bytes(&self) -> &[u8] {
        // SAFETY: the words are initialized, and any initialized memory is valid bytes.
        unsafe { std::slice::from_raw_parts((&raw const self.0).cast(), std::mem::size_of_val(&self.0)) }
    }

    pub(crate) fn from_linux(bytes: &[u8]) -> Result<Self, Errno> {
        let family = u16::from_le_bytes(bytes.get(..2).ok_or(EINVAL)?.try_into().unwrap());
        let (family, len) = match family {
            0 => (libc::AF_UNSPEC, if cfg!(target_os = "macos") { 16 } else { 2 }),
            2 => (libc::AF_INET, 16), 10 => (libc::AF_INET6, 28),
            _ => return Err(EAFNOSUPPORT),
        };
        let mut addr = Self::empty();
        // SAFETY: `len` is at most 28, inside the storage (sockaddr_storage, 128 bytes), and the
        // slice is the only use of `addr.0` while it lives.
        let dst = unsafe { std::slice::from_raw_parts_mut((&raw mut addr.0).cast::<u8>(), len) };
        if family != libc::AF_UNSPEC {
            dst[2..].copy_from_slice(bytes.get(2..len).ok_or(EINVAL)?);
        }
        // Darwin has an 8-bit length and family. The remaining IPv4/IPv6
        // layouts match Linux: network-order port and bytes, native scope ID.
        #[cfg(target_os = "macos")]
        dst[..2].copy_from_slice(&[len as u8, family as u8]);
        #[cfg(not(target_os = "macos"))]
        dst[..2].copy_from_slice(&(family as u16).to_ne_bytes());
        addr.1 = len as _;
        Ok(addr)
    }

    pub(crate) fn linux(&self) -> Result<Vec<u8>, Errno> {
        if self.1 == 0 { return Ok(Vec::new()); }
        let prefix = self.bytes()[..2].try_into().unwrap();
        #[cfg(target_os = "macos")]
        let [_, family]: [u8; 2] = prefix;
        #[cfg(not(target_os = "macos"))]
        let family = u16::from_ne_bytes(prefix);
        let (family, len) = match i32::from(family) {
            libc::AF_INET => (2u16, 16), libc::AF_INET6 => (10u16, 28),
            _ => return Err(EAFNOSUPPORT),
        };
        if (self.1 as usize) < len { return Err(EINVAL); }
        let mut out = self.bytes()[..len].to_vec();
        out[..2].copy_from_slice(&family.to_le_bytes());
        Ok(out)
    }

    pub(super) fn ptr(&self) -> *const libc::sockaddr { (&raw const self.0).cast() }
    pub(super) fn len(&self) -> libc::socklen_t { self.1 }
    pub(super) fn output(&mut self) -> (*mut libc::sockaddr, &mut libc::socklen_t) {
        ((&raw mut self.0).cast(), &mut self.1)
    }
}
