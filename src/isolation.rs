use anyhow::Result;
use std::process::Command;

// Apply to the shell before it starts. Project scripts and their descendants inherit the restriction.
#[cfg(unix)]
pub fn shell() -> Result<Command> {
    let session = crate::auth::session_path()?;
    let private = session.parent().unwrap();
    let chats = crate::history::root()?;
    if !session.try_exists()? {
        return Ok(Command::new("sh"));
    }
    #[cfg(target_os = "macos")]
    {
        let mut cmd = Command::new("/usr/bin/sandbox-exec");
        let mut profile = "(version 1)(allow default)".to_string();
        for path in [private, chats.as_path()] {
            let p = path.canonicalize().unwrap_or_else(|_| path.to_owned());
            let escaped = serde_json::to_string(&p)?;
            profile.push_str(&format!(
                "(deny file-read* file-write* (subpath {escaped}))"
            ));
        }
        cmd.args(["-p", &profile, "/bin/sh"]);
        Ok(cmd)
    }
    #[cfg(target_os = "linux")]
    {
        linux::restricted(private, &chats)
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        Ok(Command::new("sh"))
    }
}
#[cfg(target_os = "linux")]
mod linux {
    use super::*;
    use std::{
        fs, io,
        os::{
            fd::{AsRawFd, FromRawFd, OwnedFd},
            unix::{fs::OpenOptionsExt, process::CommandExt},
        },
        path::{Path, PathBuf},
    };
    const READ_FILE: u64 = 1 << 2;
    const WRITE_FILE: u64 = 1 << 1;
    #[repr(C, packed)]
    struct Beneath {
        access: u64,
        parent: i32,
    }
    fn grant(fd: &OwnedFd, root: &Path, hidden: &[PathBuf]) -> Result<()> {
        for entry in fs::read_dir(root)?.flatten() {
            let path = entry.path();
            let ty = entry.file_type()?;
            if ty.is_symlink() || hidden.contains(&path) {
                continue;
            }
            if hidden.iter().any(|h| h.starts_with(&path)) {
                grant(fd, &path, hidden)?;
                continue;
            }
            let Ok(item) = fs::OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_PATH | libc::O_NOFOLLOW)
                .open(&path)
            else {
                continue;
            };
            let rule = Beneath {
                access: READ_FILE | WRITE_FILE,
                parent: item.as_raw_fd(),
            };
            // Landlock ABI v1, path-beneath rule. No pointers are retained by the kernel.
            let status =
                unsafe { libc::syscall(libc::SYS_landlock_add_rule, fd.as_raw_fd(), 1, &rule, 0) };
            if status < 0 && ty.is_dir() {
                return Err(io::Error::last_os_error().into());
            }
        }
        Ok(())
    }
    pub(super) fn restricted(private: &Path, chats: &Path) -> Result<Command> {
        let flags = READ_FILE | WRITE_FILE;
        let raw = unsafe { libc::syscall(libc::SYS_landlock_create_ruleset, &flags, 8usize, 0) };
        anyhow::ensure!(
            raw >= 0,
            "Cannot isolate CLI credentials. Linux Landlock is unavailable."
        );
        let fd = unsafe { OwnedFd::from_raw_fd(raw as i32) };
        let mut hidden = vec![private.canonicalize()?];
        if chats.exists() {
            hidden.push(chats.canonicalize()?)
        }
        grant(&fd, Path::new("/"), &hidden)?;
        let mut cmd = Command::new("sh");
        // Only async-signal-safe syscalls between fork and exec.
        unsafe {
            cmd.pre_exec(move || {
                if libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) < 0
                    || libc::syscall(libc::SYS_landlock_restrict_self, fd.as_raw_fd(), 0) < 0
                {
                    return Err(io::Error::last_os_error());
                }
                Ok(())
            });
        }
        Ok(cmd)
    }
}
