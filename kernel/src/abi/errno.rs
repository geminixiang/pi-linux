//! Linux errno values, as a type.

use std::fmt;
use std::num::NonZeroU16;

/// A Linux AArch64 errno: 1 to 4095, the values a system call returns negated. The kernel
/// passes failures around as this type and turns one into a number in two places only:
/// `ret`, for the guest's x0, and `number`, for a field of the Linux ABI that carries one.
/// Nothing converts an integer into it except `from_linux_host` on Android, so a wait
/// status, a length, one of the C ABI's own codes (pilinux.h's PL_E_*) or an internal
/// signal cannot be returned as one: those have their own types (`mm::Fail`, `mm::Fault`,
/// `task::Error`).
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Errno(NonZeroU16);

impl Errno {
    const fn new(number: u16) -> Self {
        assert!(number <= 4095);
        match NonZeroU16::new(number) {
            Some(n) => Self(n),
            None => panic!("0 is success, not an errno"),
        }
    }

    /// What the failing system call leaves in x0.
    pub(crate) const fn ret(self) -> i64 { -(self.0.get() as i64) }

    /// The number itself, for an ABI field that holds one (SO_ERROR) and for messages.
    pub const fn number(self) -> i32 { self.0.get() as i32 }

    /// The errno of a failed call on Android, a Linux host, where the host's numbers are
    /// the guest's. A value outside the range, which no host call sets, becomes EIO.
    #[cfg(target_os = "android")]
    pub(crate) fn from_linux_host(raw: i32) -> Self {
        match u16::try_from(raw) {
            Ok(n @ 1..=4095) => Self::new(n),
            _ => EIO,
        }
    }
}

/// The number: "Linux errno 2".
impl fmt::Display for Errno {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { write!(f, "{}", self.0) }
}

macro_rules! errnos {
    ($($NAME:ident = $number:literal;)*) => {
        $(pub(crate) const $NAME: Errno = Errno::new($number);)*

        /// The name when the kernel has a constant for it: a failed assertion reads
        /// `Err(ENOENT)`.
        impl fmt::Debug for Errno {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                match *self {
                    $($NAME => f.write_str(stringify!($NAME)),)*
                    other => write!(f, "Errno({})", other.0),
                }
            }
        }
    };
}

errnos! {
    EPERM = 1;
    ENOENT = 2;
    ESRCH = 3;
    EINTR = 4;
    EIO = 5;
    ENXIO = 6;
    E2BIG = 7;
    ENOEXEC = 8;
    EBADF = 9;
    ECHILD = 10;
    EAGAIN = 11;
    ENOMEM = 12;
    EACCES = 13;
    EFAULT = 14;
    EBUSY = 16;
    EEXIST = 17;
    EXDEV = 18;
    ENOTDIR = 20;
    EISDIR = 21;
    EINVAL = 22;
    ENFILE = 23;
    EMFILE = 24;
    ENOTTY = 25;
    EFBIG = 27;
    ENOSPC = 28;
    ESPIPE = 29;
    EROFS = 30;
    EMLINK = 31;
    EPIPE = 32;
    EDOM = 33;
    ERANGE = 34;
    ENAMETOOLONG = 36;
    ENOSYS = 38;
    ENOTEMPTY = 39;
    ELOOP = 40;
    EOVERFLOW = 75;
    ENOTSOCK = 88;
    EDESTADDRREQ = 89;
    EMSGSIZE = 90;
    EPROTOTYPE = 91;
    ENOPROTOOPT = 92;
    EPROTONOSUPPORT = 93;
    ESOCKTNOSUPPORT = 94;
    ENOTSUP = 95;
    EAFNOSUPPORT = 97;
    EADDRINUSE = 98;
    EADDRNOTAVAIL = 99;
    ENETDOWN = 100;
    ENETUNREACH = 101;
    ENETRESET = 102;
    ECONNABORTED = 103;
    ECONNRESET = 104;
    ENOBUFS = 105;
    EISCONN = 106;
    ENOTCONN = 107;
    ETIMEDOUT = 110;
    ECONNREFUSED = 111;
    EHOSTUNREACH = 113;
    EALREADY = 114;
    EINPROGRESS = 115;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_errno_is_the_negative_number_in_x0() {
        assert_eq!(ENOENT.ret(), -2);
        assert_eq!(ENOENT.ret() as u64, 0xffff_ffff_ffff_fffe);
        assert_eq!((EINVAL.number(), format!("{EINVAL}"), format!("{EINVAL:?}")), (22, "22".into(), "EINVAL".into()));
        // The niche is 0, which no errno is: a result that carries one costs nothing extra.
        assert_eq!(std::mem::size_of::<Result<(), Errno>>(), 2);
    }
}
