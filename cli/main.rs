#![expect(clippy::print_stdout, clippy::print_stderr, reason = "the command line tool reports on its own stdout and stderr")]
use pilinux::task::{Options, run};
use std::ffi::OsString;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::process::ExitCode;

mod census;

const USAGE: &str = "usage: pilinux run [--root DIR | --store DIR [--raw-store] [--dns IP]...] [--interp PATH] [--strace] [--log FILE] [--stats] [--regprof] [--] /PROGRAM [ARGS...]\n       pilinux census [--unknown-words] ELF...\n       pilinux fsck STORE";

fn drive(mut args: impl Iterator<Item = OsString>) -> Result<u8, String> {
    match args.next().as_deref().and_then(|a| a.to_str()) {
        Some("census") => census::run(args),
        Some("fsck") => {
            let store = args.next().ok_or(USAGE)?;
            if args.next().is_some() { return Err(USAGE.into()); }
            let report = pilinux::fsck(Path::new(&store)).map_err(|e| format!("fsck {store:?}: Linux errno {e}"))?;
            for ino in &report.torn { eprintln!("fsck: torn object {ino:016x} zero-extended"); }
            for ino in &report.missing { eprintln!("fsck: missing object {ino:016x} recreated"); }
            println!("journal_tail={} garbage={} torn={} missing={}",
                report.journal_tail, report.garbage, report.torn.len(), report.missing.len());
            Ok(u8::from(!report.missing.is_empty()))
        }
        Some("run") => {
            let mut root = OsString::from(".");
            let mut interp = None;
            let mut store = None;
            let mut dns = Vec::new();
            let mut log_path = None;
            let (mut trace, mut stats, mut regprof, mut raw_store) = (false, false, false, false);
            let first = loop {
                let arg = args.next().ok_or(USAGE)?;
                match arg.as_bytes() {
                    b"--root" => root = args.next().ok_or(USAGE)?,
                    b"--store" => store = Some(args.next().ok_or(USAGE)?),
                    b"--raw-store" => raw_store = true,
                    b"--dns" => dns.push(args.next().ok_or(USAGE)?),
                    b"--interp" => interp = Some(args.next().ok_or(USAGE)?),
                    b"--strace" => trace = true,
                    b"--log" => log_path = Some(args.next().ok_or(USAGE)?),
                    b"--stats" => stats = true,
                    b"--regprof" => regprof = true,
                    b"--" => break args.next().ok_or(USAGE)?,
                    b if b.starts_with(b"-") => return Err(USAGE.into()),
                    _ => break arg,
                }
            };
            let args: Vec<_> = std::iter::once(first).chain(args).collect();
            let argv: Vec<_> = args.iter().map(|a| a.as_bytes()).collect();
            // Do not propagate host credentials, terminal settings or environment paths.
            let env: &[&[u8]] = &[b"PATH=/bin:/usr/bin:/sbin:/usr/sbin", b"HOME=/root", b"LC_ALL=C"];
            let mut log: Box<dyn std::io::Write> = match log_path {
                Some(path) => Box::new(std::fs::File::create(&path).map_err(|e| format!("log {path:?}: {e}"))?),
                None => Box::new(std::io::stderr()),
            };
            let dns: Vec<_> = dns.iter().map(|s| s.as_bytes()).collect();
            let report = run(Options { root: Path::new(&root), store: store.as_deref().map(Path::new), raw_store, dns: &dns, interpreter: interp.as_ref().map(|a| a.as_bytes()), trace, regprof, log: &mut log }, &argv, env)
                .map_err(|errno| format!("run {:?}: Linux errno {errno}", args[0]))?;
            if stats {
                eprint!("blocks={} bytes={}", report.blocks, report.bytes);
                if cfg!(target_os = "android") { eprint!(" spawn_to_exit_ns={}", report.elapsed.as_nanos()); }
                eprintln!();
            }
            if regprof {
                eprint!("regprof");
                for (r, n) in report.regprof[..31].iter().enumerate() { eprint!(" x{r}={n}"); }
                eprintln!(" sp={}", report.regprof[31]);
            }
            Ok(report.status)
        }
        _ => Err(USAGE.into()),
    }
}

fn main() -> ExitCode {
    match drive(std::env::args_os().skip(1)) {
        Ok(status) => ExitCode::from(status),
        Err(err) => { eprintln!("pilinux: {err}"); ExitCode::from(2) }
    }
}
