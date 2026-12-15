use std::path::{Path, PathBuf};

/// Pure parser for XDG `user-dirs.dirs` (`~/.config/user-dirs.dirs`), resolving approved
/// personal folders (`XDG_DESKTOP_DIR`, `XDG_DOWNLOAD_DIR`, `XDG_DOCUMENTS_DIR`, `XDG_MUSIC_DIR`,
/// `XDG_PICTURES_DIR`, `XDG_VIDEOS_DIR`) without invoking a shell and rejecting disabled entries
/// that point at `$HOME` itself or relative/traversal paths.
pub fn parse_xdg_user_dirs(contents: &str, home_dir: &Path) -> Vec<PathBuf> {
    const ALLOWED_XDG_KEYS: &[&str] = &[
        "XDG_DESKTOP_DIR",
        "XDG_DOWNLOAD_DIR",
        "XDG_DOCUMENTS_DIR",
        "XDG_MUSIC_DIR",
        "XDG_PICTURES_DIR",
        "XDG_VIDEOS_DIR",
    ];

    let mut out = Vec::new();
    for raw_line in contents.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, raw_val)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim();
        if !ALLOWED_XDG_KEYS.contains(&key) {
            continue;
        }
        let val = raw_val.trim();
        let unquoted = val
            .strip_prefix('"')
            .and_then(|s| s.strip_suffix('"'))
            .unwrap_or(val)
            .trim();
        if unquoted.is_empty() {
            continue;
        }

        let candidate = if unquoted == "$HOME" || unquoted == "${HOME}" {
            // XDG convention disables a directory by pointing it to `$HOME`; never approve `$HOME` root!
            continue;
        } else if let Some(rel) = unquoted
            .strip_prefix("$HOME/")
            .or_else(|| unquoted.strip_prefix("${HOME}/"))
        {
            let clean_rel = rel.trim_matches('/');
            if clean_rel.is_empty()
                || clean_rel
                    .split('/')
                    .any(|seg| seg.is_empty() || seg == "." || seg == ".." || seg.starts_with('.'))
            {
                continue;
            }
            home_dir.join(clean_rel)
        } else if unquoted.starts_with('/') {
            if unquoted.split('/').any(|seg| seg == "." || seg == "..") {
                continue;
            }
            let abs = PathBuf::from(unquoted);
            if abs == home_dir || abs == Path::new("/") {
                continue;
            }
            abs
        } else {
            continue;
        };

        if !out.contains(&candidate) {
            out.push(candidate);
        }
    }
    out
}

#[cfg(unix)]
mod imp {
    use std::path::{Path, PathBuf};

    use super::parse_xdg_user_dirs;
    use crate::domain::platform::HostOsFamily;
    use crate::platform::safety_env::{SafetyEnvironmentProvider, SafetyEnvironmentSnapshot};

    pub struct UnixSafetyEnvProvider {
        snapshot: SafetyEnvironmentSnapshot,
    }

    impl Default for UnixSafetyEnvProvider {
        fn default() -> Self {
            Self::new()
        }
    }

    impl UnixSafetyEnvProvider {
        pub fn new() -> Self {
            Self {
                snapshot: discover_unix_safety_environment(),
            }
        }
    }

    impl SafetyEnvironmentProvider for UnixSafetyEnvProvider {
        fn snapshot(&self) -> SafetyEnvironmentSnapshot {
            self.snapshot.clone()
        }
    }

    fn discover_unix_safety_environment() -> SafetyEnvironmentSnapshot {
        let os_family = HostOsFamily::current();
        // SAFETY: `geteuid` has no preconditions and is thread-safe on all POSIX targets.
        let current_uid = Some(unsafe { libc::geteuid() });

        let home_dir = std::env::var("HOME")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| s.starts_with('/') && s.len() > 1)
            .map(PathBuf::from)
            .or_else(dirs::home_dir);

        let users_root_dir = match os_family {
            HostOsFamily::Macos => Some(PathBuf::from("/Users")),
            HostOsFamily::Linux => Some(PathBuf::from("/home")),
            HostOsFamily::Windows => None,
        };

        let public_profile_dir = match os_family {
            HostOsFamily::Macos => Some(PathBuf::from("/Users/Shared")),
            _ => None,
        };

        let mut approved_personal_dirs: Vec<PathBuf> = Vec::new();
        if let Some(ref home) = home_dir {
            if os_family == HostOsFamily::Linux {
                let xdg_config = std::env::var("XDG_CONFIG_HOME")
                    .ok()
                    .filter(|s| s.starts_with('/'))
                    .map(PathBuf::from)
                    .unwrap_or_else(|| home.join(".config"));
                let user_dirs_file = xdg_config.join("user-dirs.dirs");
                if let Ok(contents) = std::fs::read_to_string(user_dirs_file) {
                    approved_personal_dirs.extend(parse_xdg_user_dirs(&contents, home));
                }
            }

            for dir_opt in [
                dirs::desktop_dir(),
                dirs::document_dir(),
                dirs::download_dir(),
                dirs::audio_dir(),
                dirs::picture_dir(),
                dirs::video_dir(),
            ] {
                if let Some(d) = dir_opt {
                    if d != *home && d != Path::new("/") && !approved_personal_dirs.contains(&d) {
                        approved_personal_dirs.push(d);
                    }
                }
            }

            if approved_personal_dirs.is_empty() {
                let fallback_subs: &[&str] = if os_family == HostOsFamily::Macos {
                    &[
                        "Desktop",
                        "Documents",
                        "Downloads",
                        "Movies",
                        "Music",
                        "Pictures",
                    ]
                } else {
                    &[
                        "Desktop",
                        "Documents",
                        "Downloads",
                        "Music",
                        "Pictures",
                        "Videos",
                    ]
                };
                for sub in fallback_subs {
                    let candidate = home.join(sub);
                    if candidate.is_dir() && !approved_personal_dirs.contains(&candidate) {
                        approved_personal_dirs.push(candidate);
                    }
                }
            }
        }

        let system_temp_dir = std::env::var("TMPDIR")
            .ok()
            .map(|s| s.trim().trim_end_matches('/').to_string())
            .filter(|s| s.starts_with('/') && s.len() > 1)
            .map(PathBuf::from)
            .or_else(|| Some(PathBuf::from("/tmp")));

        let current_exe_path = std::env::current_exe().ok();
        let mut gravity_install_dirs = Vec::new();
        if let Some(ref exe) = current_exe_path {
            if os_family == HostOsFamily::Macos {
                // If running inside `.../GRAVITY.app/Contents/MacOS/gravity`, protect the whole `.app` bundle!
                let mut cur = exe.parent();
                while let Some(anc) = cur {
                    if anc
                        .file_name()
                        .is_some_and(|n| n.to_string_lossy().to_ascii_lowercase().ends_with(".app"))
                    {
                        gravity_install_dirs.push(anc.to_path_buf());
                        break;
                    }
                    cur = anc.parent();
                }
            } else if let Some(parent) = exe.parent() {
                if parent != Path::new("/usr/bin") && parent != Path::new("/bin") {
                    gravity_install_dirs.push(parent.to_path_buf());
                }
            }
        }

        let mut program_files_dirs = Vec::new();
        if os_family == HostOsFamily::Macos {
            program_files_dirs.push(PathBuf::from("/Applications"));
            if let Some(ref home) = home_dir {
                program_files_dirs.push(home.join("Applications"));
            }
        } else {
            program_files_dirs.push(PathBuf::from("/opt"));
            program_files_dirs.push(PathBuf::from("/var/lib/flatpak"));
            program_files_dirs.push(PathBuf::from("/snap"));
        }

        SafetyEnvironmentSnapshot {
            os_family,
            current_uid,
            windows_dir: None,
            system_dir: None,
            system_x86_dir: None,
            program_files_dirs,
            program_data_dir: None,
            users_root_dir,
            public_profile_dir,
            current_user_profile_dir: home_dir,
            current_user_local_appdata_dir: dirs::data_local_dir(),
            current_user_roaming_appdata_dir: dirs::config_dir(),
            current_user_locallow_appdata_dir: None,
            current_user_approved_known_dirs: approved_personal_dirs,
            system_temp_dir,
            current_exe_path,
            gravity_install_dirs,
            extra_protected_dirs: Vec::new(),
        }
    }
}

#[cfg(unix)]
pub use imp::UnixSafetyEnvProvider;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_xdg_user_dirs_including_redirected_volumes_while_rejecting_home_root_and_dot_folders()
    {
        let sample = r#"
# Written by xdg-user-dirs-update
XDG_DESKTOP_DIR="$HOME/Desktop"
XDG_DOWNLOAD_DIR="$HOME/Downloads"
XDG_TEMPLATES_DIR="$HOME/"
XDG_PUBLICSHARE_DIR="$HOME"
XDG_DOCUMENTS_DIR="$HOME/Documents"
XDG_MUSIC_DIR="/mnt/nvme-media/AliceMusic"
XDG_PICTURES_DIR="$HOME/.hidden_not_allowed"
XDG_VIDEOS_DIR="$HOME/Videos/../etc"
"#;
        let home = Path::new("/home/alice");
        let dirs = parse_xdg_user_dirs(sample, home);
        assert_eq!(
            dirs,
            vec![
                PathBuf::from("/home/alice/Desktop"),
                PathBuf::from("/home/alice/Downloads"),
                PathBuf::from("/home/alice/Documents"),
                PathBuf::from("/mnt/nvme-media/AliceMusic"),
            ]
        );
    }
}
