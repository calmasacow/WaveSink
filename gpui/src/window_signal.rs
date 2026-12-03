use std::{
    fs::{File, OpenOptions, TryLockError},
    io,
    os::unix::{
        fs::{FileTypeExt, OpenOptionsExt, PermissionsExt},
        net::UnixDatagram,
    },
    path::PathBuf,
    time::Duration,
};

/// Repeated launcher and tray requests activate the existing GPUI window.
pub struct WindowSignal {
    socket: UnixDatagram,
    path: PathBuf,
    _lock: File,
}

impl WindowSignal {
    pub fn open(path: PathBuf) -> io::Result<Option<Self>> {
        if let Some(parent) = path.parent().filter(|dir| !dir.as_os_str().is_empty()) {
            use std::os::unix::fs::DirBuilderExt;
            std::fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(parent)?;
        }
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .open(path.with_extension("lock"))?;
        match lock.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => {
                let sender = UnixDatagram::unbound()?;
                for attempt in 0..20 {
                    match sender.send_to(b"show", &path) {
                        Ok(_) => return Ok(None),
                        Err(error)
                            if attempt < 19
                                && matches!(
                                    error.kind(),
                                    io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
                                ) =>
                        {
                            std::thread::sleep(Duration::from_millis(25));
                        }
                        Err(error) => return Err(error),
                    }
                }
                return Ok(None);
            }
            Err(TryLockError::Error(error)) => return Err(error),
        }
        match std::fs::symlink_metadata(&path) {
            Ok(meta) if meta.file_type().is_socket() => std::fs::remove_file(&path)?,
            Ok(_) => {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    "window socket path occupied",
                ));
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        let socket = UnixDatagram::bind(&path)?;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
        socket.set_nonblocking(true)?;
        Ok(Some(Self {
            socket,
            path,
            _lock: lock,
        }))
    }

    pub fn pending(&self) -> bool {
        let mut bytes = [0; 4];
        self.socket
            .recv(&mut bytes)
            .is_ok_and(|count| count == 4 && &bytes == b"show")
    }
}

impl Drop for WindowSignal {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}
