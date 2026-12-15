pub const DEFAULT_UNIX_INSTANCE_KEY: &str = "com.gravity.storagedetective.v1";

pub fn sanitize_unix_instance_key(raw: &str) -> String {
    let trimmed = raw.trim();
    if !trimmed.is_empty()
        && trimmed.len() <= 96
        && trimmed
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
    {
        trimmed.to_string()
    } else {
        DEFAULT_UNIX_INSTANCE_KEY.to_string()
    }
}

#[cfg(unix)]
mod imp {
    use std::fs::{self, OpenOptions};
    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
    use std::os::unix::io::AsRawFd;
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    use super::sanitize_unix_instance_key;
    use crate::platform::instance::{
        ActivateExistingCallback, InstanceInitOutcome, ShutdownExistingCallback,
        SingleInstanceHandle,
    };

    pub struct UnixSingleInstance {
        lock_file: Mutex<Option<std::fs::File>>,
        sock_path: PathBuf,
        exclusive: AtomicBool,
        stop_flag: Arc<AtomicBool>,
        activate_cb: Arc<Mutex<Option<ActivateExistingCallback>>>,
        shutdown_cb: Arc<Mutex<Option<ShutdownExistingCallback>>>,
    }

    impl UnixSingleInstance {
        fn resolve_secure_runtime_dir() -> Result<PathBuf, String> {
            // SAFETY: `geteuid` is thread-safe and cannot fail.
            let euid = unsafe { libc::geteuid() };

            let base_dir = std::env::var("XDG_RUNTIME_DIR")
                .ok()
                .map(|s| s.trim().to_string())
                .filter(|s| s.starts_with('/') && s.len() > 1)
                .map(|d| PathBuf::from(d).join("com.gravity.storagedetective"))
                .unwrap_or_else(|| {
                    PathBuf::from(format!("/tmp/com.gravity.storagedetective-{euid}"))
                });

            if !base_dir.exists() {
                let mut builder = fs::DirBuilder::new();
                builder.recursive(true).mode(0o700);
                builder.create(&base_dir).map_err(|e| {
                    format!(
                        "Failed creating single-instance runtime directory '{}': {e}",
                        base_dir.display()
                    )
                })?;
            }

            let meta = fs::symlink_metadata(&base_dir).map_err(|e| {
                format!(
                    "Failed inspecting single-instance runtime directory '{}': {e}",
                    base_dir.display()
                )
            })?;
            if meta.file_type().is_symlink() || !meta.is_dir() {
                return Err(format!(
                    "Runtime directory '{}' is a symlink or non-directory; refusing unsafe IPC lock.",
                    base_dir.display()
                ));
            }
            if meta.uid() != euid {
                return Err(format!(
                    "Runtime directory '{}' is not owned by UID {euid}; refusing unsafe IPC lock.",
                    base_dir.display()
                ));
            }
            let _ = fs::set_permissions(&base_dir, fs::Permissions::from_mode(0o700));
            Ok(base_dir)
        }

        fn paths_for_key(raw_key: &str) -> Result<(PathBuf, PathBuf), String> {
            let key = sanitize_unix_instance_key(raw_key);
            let dir = Self::resolve_secure_runtime_dir()?;
            Ok((
                dir.join(format!("{key}.lock")),
                dir.join(format!("{key}.sock")),
            ))
        }

        pub fn acquire_or_activate(raw_key: &str) -> Result<InstanceInitOutcome, String> {
            let (lock_path, sock_path) = Self::paths_for_key(raw_key)?;

            let lock_file = OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .truncate(false)
                .mode(0o600)
                .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
                .open(&lock_path)
                .map_err(|e| {
                    format!(
                        "Failed opening single-instance lock '{}': {e}",
                        lock_path.display()
                    )
                })?;

            // SAFETY: `lock_file.as_raw_fd()` is a valid open descriptor.
            let flock_rc =
                unsafe { libc::flock(lock_file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
            if flock_rc != 0 {
                let errno = std::io::Error::last_os_error()
                    .raw_os_error()
                    .unwrap_or(libc::EIO);
                if errno == libc::EWOULDBLOCK || errno == libc::EAGAIN {
                    let _ =
                        Self::send_ipc_command(&sock_path, "ACTIVATE\n", Duration::from_secs(2));
                    return Ok(InstanceInitOutcome::SecondaryActivated);
                }
                return Err(format!(
                    "Failed acquiring flock on '{}' (errno {errno}).",
                    lock_path.display()
                ));
            }

            // We own the exclusive OS `flock`! Remove any stale socket file before binding.
            if sock_path.exists() {
                let _ = fs::remove_file(&sock_path);
            }
            let listener = UnixListener::bind(&sock_path).map_err(|e| {
                format!(
                    "Failed binding single-instance Unix socket '{}': {e}",
                    sock_path.display()
                )
            })?;
            let _ = fs::set_permissions(&sock_path, fs::Permissions::from_mode(0o600));
            let _ = listener.set_nonblocking(true);

            let stop_flag = Arc::new(AtomicBool::new(false));
            let activate_cb: Arc<Mutex<Option<ActivateExistingCallback>>> =
                Arc::new(Mutex::new(None));
            let shutdown_cb: Arc<Mutex<Option<ShutdownExistingCallback>>> =
                Arc::new(Mutex::new(None));

            let stop_for_thread = Arc::clone(&stop_flag);
            let act_for_thread = Arc::clone(&activate_cb);
            let shut_for_thread = Arc::clone(&shutdown_cb);
            let _ = std::thread::Builder::new()
                .name("gravity-unix-instance-ipc".into())
                .spawn(move || {
                    while !stop_for_thread.load(Ordering::Acquire) {
                        match listener.accept() {
                            Ok((mut stream, _)) => {
                                let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
                                let _ = stream.set_write_timeout(Some(Duration::from_millis(500)));
                                let mut line = String::new();
                                let mut reader = BufReader::new(&stream);
                                if reader.read_line(&mut line).is_ok() {
                                    match line.trim() {
                                        "ACTIVATE" => {
                                            let cb =
                                                act_for_thread.lock().ok().and_then(|g| g.clone());
                                            if let Some(f) = cb {
                                                f();
                                            }
                                            let _ = stream.write_all(b"OK\n");
                                        }
                                        "SHUTDOWN" => {
                                            let _ = stream.write_all(b"OK\n");
                                            let _ = stream.flush();
                                            let cb =
                                                shut_for_thread.lock().ok().and_then(|g| g.clone());
                                            if let Some(f) = cb {
                                                f();
                                            }
                                        }
                                        _ => {}
                                    }
                                }
                            }
                            Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                                std::thread::sleep(Duration::from_millis(120));
                            }
                            Err(_) => {
                                std::thread::sleep(Duration::from_millis(200));
                            }
                        }
                    }
                });

            let handle = Arc::new(Self {
                lock_file: Mutex::new(Some(lock_file)),
                sock_path,
                exclusive: AtomicBool::new(true),
                stop_flag,
                activate_cb,
                shutdown_cb,
            });
            Ok(InstanceInitOutcome::Primary(handle))
        }

        pub fn signal_existing_instance_shutdown(
            raw_key: &str,
            timeout: Duration,
        ) -> Result<bool, String> {
            let (lock_path, sock_path) = Self::paths_for_key(raw_key)?;
            if !lock_path.exists() {
                return Ok(false);
            }
            let _ = Self::send_ipc_command(&sock_path, "SHUTDOWN\n", Duration::from_secs(2));
            let deadline = Instant::now() + timeout;
            while Instant::now() < deadline {
                if let Ok(test_file) = OpenOptions::new()
                    .read(true)
                    .write(true)
                    .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
                    .open(&lock_path)
                {
                    let rc = unsafe {
                        libc::flock(test_file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB)
                    };
                    if rc == 0 {
                        let _ = unsafe { libc::flock(test_file.as_raw_fd(), libc::LOCK_UN) };
                        return Ok(true);
                    }
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            Err("Timed out waiting for existing GRAVITY instance to exit.".into())
        }

        fn send_ipc_command(sock_path: &Path, cmd: &str, timeout: Duration) -> Result<(), String> {
            let mut stream =
                UnixStream::connect(sock_path).map_err(|e| format!("IPC connect failed: {e}"))?;
            let _ = stream.set_write_timeout(Some(timeout));
            let _ = stream.set_read_timeout(Some(timeout));
            stream
                .write_all(cmd.as_bytes())
                .map_err(|e| format!("IPC write failed: {e}"))?;
            let _ = stream.flush();
            Ok(())
        }
    }

    impl SingleInstanceHandle for UnixSingleInstance {
        fn is_exclusive_owner(&self) -> bool {
            self.exclusive.load(Ordering::Acquire)
        }

        fn set_activate_callback(&self, cb: ActivateExistingCallback) {
            if let Ok(mut g) = self.activate_cb.lock() {
                *g = Some(cb);
            }
        }

        fn set_shutdown_callback(&self, cb: ShutdownExistingCallback) {
            if let Ok(mut g) = self.shutdown_cb.lock() {
                *g = Some(cb);
            }
        }

        fn shutdown(&self) {
            self.stop_flag.store(true, Ordering::Release);
            self.exclusive.store(false, Ordering::Release);
            let _ = fs::remove_file(&self.sock_path);
            if let Ok(mut guard) = self.lock_file.lock() {
                if let Some(f) = guard.take() {
                    let _ = unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_UN) };
                    drop(f);
                }
            }
        }
    }
}

#[cfg(unix)]
pub use imp::UnixSingleInstance;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitizes_unix_instance_keys_against_path_traversal() {
        assert_eq!(
            sanitize_unix_instance_key("gravity.test_key-1"),
            "gravity.test_key-1"
        );
        assert_eq!(
            sanitize_unix_instance_key("../etc/passwd"),
            DEFAULT_UNIX_INSTANCE_KEY
        );
        assert_eq!(sanitize_unix_instance_key(""), DEFAULT_UNIX_INSTANCE_KEY);
    }

    #[cfg(unix)]
    #[test]
    fn native_unix_single_instance_enforces_lock_secondary_activation_and_shutdown_ipc() {
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::Arc;
        use std::time::Duration;

        use crate::platform::instance::InstanceInitOutcome;

        let unique_key = format!("gravity.test.inst.{}", std::process::id());
        let primary = match UnixSingleInstance::acquire_or_activate(&unique_key)
            .expect("acquire primary lock")
        {
            InstanceInitOutcome::Primary(h) => h,
            InstanceInitOutcome::SecondaryActivated => panic!("expected primary lock"),
        };
        assert!(primary.is_exclusive_owner());

        let activated = Arc::new(AtomicBool::new(false));
        let activated_cb = Arc::clone(&activated);
        primary.set_activate_callback(Arc::new(move || {
            activated_cb.store(true, Ordering::SeqCst);
        }));

        // Second launch in the same runtime dir signals ACTIVATE and exits as SecondaryActivated
        let second = UnixSingleInstance::acquire_or_activate(&unique_key)
            .expect("secondary attempt succeeds");
        assert!(matches!(second, InstanceInitOutcome::SecondaryActivated));

        for _ in 0..20 {
            if activated.load(Ordering::SeqCst) {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(
            activated.load(Ordering::SeqCst),
            "primary must receive ACTIVATE callback"
        );

        let primary_for_shut = Arc::clone(&primary);
        primary.set_shutdown_callback(Arc::new(move || {
            primary_for_shut.shutdown();
        }));

        let stopped = UnixSingleInstance::signal_existing_instance_shutdown(
            &unique_key,
            Duration::from_secs(3),
        )
        .expect("shutdown signal");
        assert!(stopped);
        assert!(!primary.is_exclusive_owner());
    }
}
