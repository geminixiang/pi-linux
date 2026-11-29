use super::*;
use std::net::IpAddr;

pub(crate) const MAX_SERVERS: usize = 16;

pub(crate) fn resolv_conf<'a>(servers: impl IntoIterator<Item = &'a [u8]>) -> Result<Vec<u8>, Errno> {
    let mut contents = String::new();
    for (i, bytes) in servers.into_iter().enumerate() {
        if i >= MAX_SERVERS || bytes.len() > 64 { return Err(abi::EINVAL); }
        let text = std::str::from_utf8(bytes).map_err(|_| abi::EINVAL)?;
        let (ip, scope) = text.split_once('%').map_or((text, None), |(ip, scope)| (ip, Some(scope)));
        let ip = ip.parse::<IpAddr>().map_err(|_| abi::EINVAL)?;
        use std::fmt::Write;
        write!(contents, "nameserver {ip}").unwrap();
        if let Some(scope) = scope {
            if !ip.is_ipv6() { return Err(abi::EINVAL); }
            let id = scope.parse::<u32>().map_err(|_| abi::EINVAL)?;
            write!(contents, "%{id}").unwrap();
        }
        contents.push('\n');
    }
    Ok(contents.into_bytes())
}

impl Vfs {
    pub(crate) fn write_resolv_conf(&mut self, contents: &[u8]) -> Result<(), Errno> {
        if contents.is_empty() { return Ok(()); }
        let path = b"/etc/resolv.conf";
        // Do not dirty a clean store just to reinstall the same nameservers.
        // Keep the existing write/error path for other backends, symlinks,
        // short reads, and any change in the file.
        if let Ok(node @ Node::Store(_)) = self.resolve(None, path, false)
            && self.getattr(&node).is_ok_and(|st| st.mode & S_IFMT == S_IFREG && st.size == contents.len() as i64)
        {
            let mut current = vec![0; contents.len()];
            if self.backend(&node).read_at(&node, &mut current, 0) == Ok(contents.len()) && current == contents {
                return Ok(());
            }
        }
        let f = self.open(None, path, abi::O_CREAT | abi::O_TRUNC | abi::O_NOFOLLOW | abi::O_WRONLY, 0o644)?;
        if f.write_at(self, contents, 0)?.0 != contents.len() { return Err(abi::EIO); }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_only_literal_nameservers() {
        assert_eq!(resolv_conf([&b"1.1.1.1"[..], b"fe80::1%4"]).unwrap(), b"nameserver 1.1.1.1\nnameserver fe80::1%4\n");
        for bad in [&b"::1\nsearch example.org"[..], b"localhost", b"1.1.1.1%4", b"::1%en0"] {
            assert_eq!(resolv_conf([bad]), Err(abi::EINVAL));
        }
    }
}
