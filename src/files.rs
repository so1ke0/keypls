use crate::Res;
#[cfg(windows)]
use crate::wide;
#[cfg(unix)]
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
#[cfg(windows)]
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::{
    fs::{self, OpenOptions},
    io::{Read, Write},
    path::Path,
    sync::atomic::{AtomicU64, Ordering},
};
#[cfg(windows)]
use windows::{Win32::Storage::FileSystem::*, core::PCWSTR};
use zeroize::Zeroizing;

const LIMIT: u64 = 8 * 1024 * 1024;
const IO: &str = "file_access_error";
static NEXT: AtomicU64 = AtomicU64::new(0);

pub fn read(path: &Path) -> Res<Option<Zeroizing<String>>> {
    let mut opts = OpenOptions::new();
    #[cfg(windows)]
    opts.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0);
    #[cfg(unix)]
    opts.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    let f = match opts.read(true).open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        _ => return Err(IO),
    };
    let meta = f.metadata().map_err(|_| IO)?;
    #[cfg(windows)]
    if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
        return Err("unsupported_file");
    }
    if !meta.is_file() || meta.len() > LIMIT {
        return Err("unsupported_file");
    }
    let mut bytes = Zeroizing::new(Vec::with_capacity(meta.len() as usize + 1));
    f.take(LIMIT + 1).read_to_end(&mut bytes).map_err(|_| IO)?;
    if bytes.len() as u64 > LIMIT || bytes.contains(&0) {
        return Err("unsupported_file");
    }
    let s = std::str::from_utf8(&bytes).map_err(|_| "invalid_utf8")?;
    Ok(Some(Zeroizing::new(s.to_owned())))
}

pub fn commit(path: &Path, before: Option<&str>, after: &str) -> Res<()> {
    if after.len() as u64 > LIMIT {
        return Err("file_too_large");
    }
    let temp = path.with_file_name(format!(
        ".keypls-{}-{}.tmp",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let mut options = OpenOptions::new();
    #[cfg(windows)]
    options.share_mode(0);
    #[cfg(unix)]
    {
        options.mode(0o600);
        if before.is_some() {
            let m = fs::symlink_metadata(path).map_err(|_| IO)?;
            if m.uid() != unsafe { libc::geteuid() } || m.nlink() != 1 || m.mode() & 0o200 == 0 {
                return Err("unsafe_permissions");
            }
        }
    }
    let mut f = options
        .write(true)
        .create_new(true)
        .open(&temp)
        .map_err(|_| IO)?;
    let written = f.write_all(after.as_bytes()).and_then(|_| f.sync_all());
    drop(f);
    let result = (|| {
        written.map_err(|_| IO)?;
        if read(path)?.as_ref().map(|s| s.as_str()) != before {
            return Err("file_changed");
        }
        #[cfg(unix)]
        {
            if before.is_some() {
                fs::rename(&temp, path).map_err(|_| IO)
            } else {
                fs::hard_link(&temp, path).map_err(|_| IO)?;
                fs::remove_file(&temp).map_err(|_| IO)
            }
        }
        #[cfg(windows)]
        {
            let dest = wide(path.to_str().ok_or(IO)?);
            let src = wide(temp.to_str().ok_or(IO)?);
            unsafe {
                if before.is_some() {
                    ReplaceFileW(
                        PCWSTR(dest.as_ptr()),
                        PCWSTR(src.as_ptr()),
                        PCWSTR::null(),
                        REPLACE_FILE_FLAGS(0),
                        None,
                        None,
                    )
                } else {
                    MoveFileW(PCWSTR(src.as_ptr()), PCWSTR(dest.as_ptr()))
                }
                .map_err(|_| IO)
            }
        }
    })();
    if result.is_err() {
        let _ = fs::remove_file(temp);
    }
    result
}
