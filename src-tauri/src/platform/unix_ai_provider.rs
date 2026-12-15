/// Escapes a string value for inclusion inside double quotes in a `curl --config -` stdin payload,
/// rejecting control characters so header/config injection is impossible.
pub fn escape_curl_config_quoted(raw: &str) -> Result<String, String> {
    if raw.chars().any(|c| c == '\0' || c == '\r' || c == '\n') {
        return Err("Invalid control characters in HTTP header or URL.".into());
    }
    let mut out = String::with_capacity(raw.len() + 8);
    for ch in raw.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => {
                return Err("Control character rejected in HTTP transport configuration.".into());
            }
            c => out.push(c),
        }
    }
    Ok(out)
}

#[cfg(target_os = "macos")]
mod macos_keychain {
    use std::os::raw::{c_char, c_void};
    use std::ptr;

    use crate::platform::ai_provider::SecretStore;

    const SERVICE_NAME: &[u8] = b"com.gravity.storagedetective";
    const ACCOUNT_NAME: &[u8] = b"ai_api_key";
    const ERR_SEC_SUCCESS: i32 = 0;
    const ERR_SEC_ITEM_NOT_FOUND: i32 = -25300;

    #[link(name = "Security", kind = "framework")]
    extern "C" {
        fn SecKeychainFindGenericPassword(
            keychainOrArray: *const c_void,
            serviceNameLength: u32,
            serviceName: *const c_char,
            accountNameLength: u32,
            accountName: *const c_char,
            passwordLength: *mut u32,
            passwordData: *mut *mut c_void,
            itemRef: *mut *mut c_void,
        ) -> i32;

        fn SecKeychainAddGenericPassword(
            keychain: *mut c_void,
            serviceNameLength: u32,
            serviceName: *const c_char,
            accountNameLength: u32,
            accountName: *const c_char,
            passwordLength: u32,
            passwordData: *const c_void,
            itemRef: *mut *mut c_void,
        ) -> i32;

        fn SecKeychainItemModifyAttributesAndData(
            itemRef: *mut c_void,
            attrList: *const c_void,
            length: u32,
            data: *const c_void,
        ) -> i32;

        fn SecKeychainItemDelete(itemRef: *mut c_void) -> i32;

        fn SecKeychainItemFreeContent(attrList: *mut c_void, data: *mut c_void) -> i32;
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    extern "C" {
        fn CFRelease(cf: *const c_void);
    }

    pub struct MacosKeychainSecretStore;

    impl Default for MacosKeychainSecretStore {
        fn default() -> Self {
            Self::new()
        }
    }

    impl MacosKeychainSecretStore {
        pub fn new() -> Self {
            Self
        }
    }

    impl SecretStore for MacosKeychainSecretStore {
        fn is_available(&self) -> bool {
            true
        }

        fn save_secret(&self, raw_secret: &str) -> Result<(), String> {
            let trimmed = raw_secret.trim();
            if trimmed.is_empty() {
                return Err("Enter a non-empty API key before saving.".into());
            }
            if trimmed.len() > 512 || trimmed.chars().any(char::is_control) {
                return Err("API key length or format is invalid.".into());
            }

            let mut existing_item: *mut c_void = ptr::null_mut();
            // SAFETY: Pointers and byte lengths match static `SERVICE_NAME` / `ACCOUNT_NAME` slices.
            let find_status = unsafe {
                SecKeychainFindGenericPassword(
                    ptr::null(),
                    SERVICE_NAME.len() as u32,
                    SERVICE_NAME.as_ptr().cast(),
                    ACCOUNT_NAME.len() as u32,
                    ACCOUNT_NAME.as_ptr().cast(),
                    ptr::null_mut(),
                    ptr::null_mut(),
                    &mut existing_item,
                )
            };

            if find_status == ERR_SEC_SUCCESS && !existing_item.is_null() {
                let mod_status = unsafe {
                    SecKeychainItemModifyAttributesAndData(
                        existing_item,
                        ptr::null(),
                        trimmed.len() as u32,
                        trimmed.as_ptr().cast(),
                    )
                };
                unsafe {
                    CFRelease(existing_item);
                }
                if mod_status == ERR_SEC_SUCCESS {
                    return Ok(());
                }
                return Err(format!(
                    "macOS Keychain refused updating API key (OSStatus {mod_status})."
                ));
            }

            let add_status = unsafe {
                SecKeychainAddGenericPassword(
                    ptr::null_mut(),
                    SERVICE_NAME.len() as u32,
                    SERVICE_NAME.as_ptr().cast(),
                    ACCOUNT_NAME.len() as u32,
                    ACCOUNT_NAME.as_ptr().cast(),
                    trimmed.len() as u32,
                    trimmed.as_ptr().cast(),
                    ptr::null_mut(),
                )
            };
            if add_status == ERR_SEC_SUCCESS {
                Ok(())
            } else {
                Err(format!(
                    "macOS Keychain refused storing API key (OSStatus {add_status})."
                ))
            }
        }

        fn load_secret(&self) -> Result<Option<String>, String> {
            let mut pw_len: u32 = 0;
            let mut pw_data: *mut c_void = ptr::null_mut();
            // SAFETY: `pw_data` buffer allocated by Security.framework is freed immediately via `SecKeychainItemFreeContent`.
            let status = unsafe {
                SecKeychainFindGenericPassword(
                    ptr::null(),
                    SERVICE_NAME.len() as u32,
                    SERVICE_NAME.as_ptr().cast(),
                    ACCOUNT_NAME.len() as u32,
                    ACCOUNT_NAME.as_ptr().cast(),
                    &mut pw_len,
                    &mut pw_data,
                    ptr::null_mut(),
                )
            };
            if status == ERR_SEC_ITEM_NOT_FOUND {
                return Ok(None);
            }
            if status != ERR_SEC_SUCCESS {
                return Err(format!("macOS Keychain lookup returned OSStatus {status}."));
            }
            if pw_data.is_null() || pw_len == 0 {
                if !pw_data.is_null() {
                    unsafe {
                        let _ = SecKeychainItemFreeContent(ptr::null_mut(), pw_data);
                    }
                }
                return Ok(None);
            }
            let slice =
                unsafe { std::slice::from_raw_parts(pw_data.cast::<u8>(), pw_len as usize) };
            let secret = String::from_utf8_lossy(slice).trim().to_string();
            unsafe {
                let _ = SecKeychainItemFreeContent(ptr::null_mut(), pw_data);
            }
            if secret.is_empty() {
                Ok(None)
            } else {
                Ok(Some(secret))
            }
        }

        fn clear_secret(&self) -> Result<(), String> {
            let mut item_ref: *mut c_void = ptr::null_mut();
            let status = unsafe {
                SecKeychainFindGenericPassword(
                    ptr::null(),
                    SERVICE_NAME.len() as u32,
                    SERVICE_NAME.as_ptr().cast(),
                    ACCOUNT_NAME.len() as u32,
                    ACCOUNT_NAME.as_ptr().cast(),
                    ptr::null_mut(),
                    ptr::null_mut(),
                    &mut item_ref,
                )
            };
            if status == ERR_SEC_ITEM_NOT_FOUND {
                return Ok(());
            }
            if status == ERR_SEC_SUCCESS && !item_ref.is_null() {
                let del_status = unsafe { SecKeychainItemDelete(item_ref) };
                unsafe {
                    CFRelease(item_ref);
                }
                if del_status != ERR_SEC_SUCCESS && del_status != ERR_SEC_ITEM_NOT_FOUND {
                    return Err(format!(
                        "macOS Keychain delete returned OSStatus {del_status}."
                    ));
                }
            }
            Ok(())
        }
    }
}

#[cfg(target_os = "linux")]
mod linux_secret_service {
    use std::io::Write;
    use std::process::{Command, Stdio};

    use crate::platform::ai_provider::SecretStore;

    /// Stores optional AI API keys exclusively in the Linux desktop Secret Service keyring
    /// (GNOME Keyring / KDE Wallet via `libsecret`'s `secret-tool`) passing secrets strictly over
    /// `stdin` (never `argv`, plaintext files, logs, or SQLite). If `secret-tool` or a D-Bus
    /// session keyring is unavailable, `is_available()` returns `false` and `save_secret` fails closed.
    pub struct LinuxSecretToolStore {
        available: bool,
    }

    impl Default for LinuxSecretToolStore {
        fn default() -> Self {
            Self::new()
        }
    }

    impl LinuxSecretToolStore {
        pub fn new() -> Self {
            let has_dbus = std::env::var_os("DBUS_SESSION_BUS_ADDRESS").is_some();
            let has_binary = Command::new("secret-tool")
                .arg("--version")
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .is_ok();
            Self {
                available: has_dbus && has_binary,
            }
        }
    }

    impl SecretStore for LinuxSecretToolStore {
        fn is_available(&self) -> bool {
            self.available
        }

        fn save_secret(&self, raw_secret: &str) -> Result<(), String> {
            if !self.available {
                return Err(
                    "Linux Secret Service (`secret-tool` / D-Bus keyring) is unavailable in this session. GRAVITY never stores API keys in plaintext; install `libsecret-tools` or use GRAVITY's built-in offline storage summary."
                        .into(),
                );
            }
            let trimmed = raw_secret.trim();
            if trimmed.is_empty() {
                return Err("Enter a non-empty API key before saving.".into());
            }
            if trimmed.len() > 512 || trimmed.chars().any(char::is_control) {
                return Err("API key length or format is invalid.".into());
            }

            let mut child = Command::new("secret-tool")
                .args([
                    "store",
                    "--label=GRAVITY Optional AI Summary API Key",
                    "service",
                    "com.gravity.storagedetective",
                    "account",
                    "ai_api_key",
                ])
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .map_err(|e| format!("Failed launching secret-tool: {e}"))?;

            if let Some(mut stdin) = child.stdin.take() {
                stdin
                    .write_all(trimmed.as_bytes())
                    .map_err(|e| format!("Failed piping secret to secret-tool: {e}"))?;
            }
            let status = child
                .wait()
                .map_err(|e| format!("Failed waiting for secret-tool: {e}"))?;
            if status.success() {
                Ok(())
            } else {
                Err("Linux Secret Service keyring rejected storing the API key (ensure your desktop keyring is unlocked).".into())
            }
        }

        fn load_secret(&self) -> Result<Option<String>, String> {
            if !self.available {
                return Ok(None);
            }
            let out = Command::new("secret-tool")
                .args([
                    "lookup",
                    "service",
                    "com.gravity.storagedetective",
                    "account",
                    "ai_api_key",
                ])
                .stdin(Stdio::null())
                .stderr(Stdio::null())
                .output()
                .map_err(|e| format!("Failed querying secret-tool: {e}"))?;
            if !out.status.success() {
                return Ok(None);
            }
            let secret = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if secret.is_empty() {
                Ok(None)
            } else {
                Ok(Some(secret))
            }
        }

        fn clear_secret(&self) -> Result<(), String> {
            if !self.available {
                return Ok(());
            }
            let _ = Command::new("secret-tool")
                .args([
                    "clear",
                    "service",
                    "com.gravity.storagedetective",
                    "account",
                    "ai_api_key",
                ])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
            Ok(())
        }
    }
}

#[cfg(unix)]
mod unix_http {
    use std::io::{Read, Write};
    use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
    use std::process::{Command, Stdio};
    use std::time::Duration;

    use super::escape_curl_config_quoted;
    use crate::domain::settings::AiProviderFormat;
    use crate::platform::ai_provider::{
        build_provider_request_body, extract_provider_completion_text,
        AiCompletionTransportRequest, AiCompletionTransportResponse, AiProviderClient,
        AiProviderError, MAX_PROVIDER_RESPONSE_BYTES,
    };

    pub struct UnixAiHttpClient;

    impl Default for UnixAiHttpClient {
        fn default() -> Self {
            Self::new()
        }
    }

    impl UnixAiHttpClient {
        pub fn new() -> Self {
            Self
        }

        fn send_loopback_http(
            req: &AiCompletionTransportRequest,
            body_json: &str,
        ) -> Result<(u16, String), AiProviderError> {
            let addr_str = if req.endpoint.host_for_connect.contains(':') {
                format!("[{}]:{}", req.endpoint.host_for_connect, req.endpoint.port)
            } else {
                format!("{}:{}", req.endpoint.host_for_connect, req.endpoint.port)
            };
            let addrs: Vec<SocketAddr> = addr_str
                .to_socket_addrs()
                .map_err(|e| AiProviderError::OfflineOrUnreachable(e.to_string()))?
                .filter(|a| a.ip().is_loopback())
                .collect();
            let Some(&first_addr) = addrs.first() else {
                return Err(AiProviderError::OfflineOrUnreachable(
                    "Endpoint did not resolve to a loopback IP address.".into(),
                ));
            };

            let mut stream = TcpStream::connect_timeout(&first_addr, Duration::from_secs(5))
                .map_err(|e| {
                    AiProviderError::OfflineOrUnreachable(format!("loopback connect failed: {e}"))
                })?;
            let _ = stream.set_read_timeout(Some(Duration::from_secs(25)));
            let _ = stream.set_write_timeout(Some(Duration::from_secs(10)));

            let mut auth_header = String::new();
            if let Some(ref key) = req.api_key {
                let trimmed_key = key.trim();
                if !trimmed_key.is_empty() {
                    let _ = escape_curl_config_quoted(trimmed_key)
                        .map_err(AiProviderError::RedirectConfigurationFailed)?;
                    match req.provider_format {
                        AiProviderFormat::GoogleGemini => {
                            auth_header = format!("x-goog-api-key: {trimmed_key}\r\n");
                        }
                        AiProviderFormat::OpenaiCompatible | AiProviderFormat::OllamaChat => {
                            auth_header = format!("Authorization: Bearer {trimmed_key}\r\n");
                        }
                    }
                }
            }

            let host_header = if req.endpoint.host_for_connect.contains(':') {
                format!("[{}]:{}", req.endpoint.host_for_connect, req.endpoint.port)
            } else {
                format!("{}:{}", req.endpoint.host_for_connect, req.endpoint.port)
            };
            let raw_http = format!(
                "POST {} HTTP/1.1\r\nHost: {host_header}\r\nUser-Agent: GRAVITY-StorageDetective/1.3\r\nContent-Type: application/json\r\nAccept: application/json\r\n{auth_header}Content-Length: {}\r\nConnection: close\r\n\r\n{}",
                req.endpoint.path_and_query,
                body_json.len(),
                body_json
            );

            stream
                .write_all(raw_http.as_bytes())
                .map_err(|e| AiProviderError::OfflineOrUnreachable(e.to_string()))?;
            let _ = stream.flush();

            let mut resp_bytes = Vec::with_capacity(8192);
            stream
                .take((MAX_PROVIDER_RESPONSE_BYTES + 8192) as u64)
                .read_to_end(&mut resp_bytes)
                .map_err(|e| {
                    if e.kind() == std::io::ErrorKind::TimedOut
                        || e.kind() == std::io::ErrorKind::WouldBlock
                    {
                        AiProviderError::Timeout
                    } else {
                        AiProviderError::OfflineOrUnreachable(e.to_string())
                    }
                })?;

            let resp_text = String::from_utf8_lossy(&resp_bytes);
            let Some((head, raw_body)) = resp_text.split_once("\r\n\r\n") else {
                return Err(AiProviderError::InvalidResponse(
                    "Malformed HTTP response header.".into(),
                ));
            };
            let status_line = head.lines().next().unwrap_or("");
            let status_code = status_line
                .split_whitespace()
                .nth(1)
                .and_then(|s| s.parse::<u16>().ok())
                .ok_or_else(|| {
                    AiProviderError::InvalidResponse("Missing HTTP status code.".into())
                })?;

            if raw_body.len() > MAX_PROVIDER_RESPONSE_BYTES {
                return Err(AiProviderError::InvalidResponse(
                    "Response exceeded 64 KiB safety limit.".into(),
                ));
            }
            Ok((status_code, raw_body.to_string()))
        }

        fn send_https_via_curl_stdin(
            req: &AiCompletionTransportRequest,
            body_json: &str,
        ) -> Result<(u16, String), AiProviderError> {
            let escaped_url = escape_curl_config_quoted(&req.endpoint.normalized_url)
                .map_err(AiProviderError::RedirectConfigurationFailed)?;
            let escaped_body = escape_curl_config_quoted(body_json)
                .map_err(AiProviderError::RedirectConfigurationFailed)?;

            let mut config_lines = String::with_capacity(body_json.len() + 512);
            config_lines.push_str(&format!("url = \"{escaped_url}\"\n"));
            config_lines.push_str("request = \"POST\"\n");
            config_lines.push_str("max-redirs = 0\n");
            config_lines.push_str("proto = \"=https\"\n");
            config_lines.push_str("connect-timeout = 8\n");
            config_lines.push_str("max-time = 25\n");
            config_lines.push_str("header = \"Content-Type: application/json\"\n");
            config_lines.push_str("header = \"Accept: application/json\"\n");
            config_lines.push_str("user-agent = \"GRAVITY-StorageDetective/1.3\"\n");

            if let Some(ref key) = req.api_key {
                let trimmed_key = key.trim();
                if !trimmed_key.is_empty() {
                    let clean_key = escape_curl_config_quoted(trimmed_key)
                        .map_err(AiProviderError::RedirectConfigurationFailed)?;
                    match req.provider_format {
                        AiProviderFormat::GoogleGemini => {
                            config_lines
                                .push_str(&format!("header = \"x-goog-api-key: {clean_key}\"\n"));
                        }
                        AiProviderFormat::OpenaiCompatible | AiProviderFormat::OllamaChat => {
                            config_lines.push_str(&format!(
                                "header = \"Authorization: Bearer {clean_key}\"\n"
                            ));
                        }
                    }
                }
            }
            config_lines.push_str(&format!("data-raw = \"{escaped_body}\"\n"));

            let curl_bin = if std::path::Path::new("/usr/bin/curl").exists() {
                "/usr/bin/curl"
            } else {
                "curl"
            };

            // Pass URL, API key headers, and body strictly over `stdin` (`--config -`), NEVER in `argv`,
            // and omit `--location` so HTTP 3xx redirects are never followed!
            let mut child = Command::new(curl_bin)
                .args([
                    "--silent",
                    "--show-error",
                    "--max-filesize",
                    "65536",
                    "--write-out",
                    "\n__GRAVITY_HTTP_STATUS__:%{http_code}",
                    "--config",
                    "-",
                ])
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .map_err(|e| {
                    AiProviderError::OfflineOrUnreachable(format!(
                        "HTTPS transport (`curl`) unavailable: {e}"
                    ))
                })?;

            if let Some(mut stdin) = child.stdin.take() {
                stdin.write_all(config_lines.as_bytes()).map_err(|e| {
                    AiProviderError::OfflineOrUnreachable(format!("HTTPS stdin error: {e}"))
                })?;
            }

            let out = child
                .wait_with_output()
                .map_err(|e| AiProviderError::OfflineOrUnreachable(e.to_string()))?;

            let stdout_str = String::from_utf8_lossy(&out.stdout);
            if let Some((body_part, status_part)) =
                stdout_str.rsplit_once("\n__GRAVITY_HTTP_STATUS__:")
            {
                if let Ok(code) = status_part.trim().parse::<u16>() {
                    if code > 0 {
                        if body_part.len() > MAX_PROVIDER_RESPONSE_BYTES {
                            return Err(AiProviderError::InvalidResponse(
                                "Response exceeded 64 KiB safety limit.".into(),
                            ));
                        }
                        return Ok((code, body_part.to_string()));
                    }
                }
            }

            if out.status.code() == Some(28) {
                return Err(AiProviderError::Timeout);
            }
            let stderr_msg = String::from_utf8_lossy(&out.stderr).trim().to_string();
            Err(AiProviderError::OfflineOrUnreachable(
                if stderr_msg.is_empty() {
                    "HTTPS request did not complete.".into()
                } else {
                    stderr_msg
                },
            ))
        }
    }

    impl AiProviderClient for UnixAiHttpClient {
        fn send_completion(
            &self,
            req: &AiCompletionTransportRequest,
        ) -> Result<AiCompletionTransportResponse, AiProviderError> {
            let body_bytes =
                build_provider_request_body(req).map_err(AiProviderError::InvalidResponse)?;
            let body_json = String::from_utf8(body_bytes)
                .map_err(|e| AiProviderError::InvalidResponse(e.to_string()))?;

            let (status, raw_body) = if !req.endpoint.use_tls {
                if !req.endpoint.is_loopback {
                    return Err(AiProviderError::RedirectConfigurationFailed(
                        "Plain HTTP is restricted strictly to local loopback endpoints.".into(),
                    ));
                }
                Self::send_loopback_http(req, &body_json)?
            } else {
                Self::send_https_via_curl_stdin(req, &body_json)?
            };

            if (300..=399).contains(&status) {
                return Err(AiProviderError::RedirectBlocked { status });
            }
            if status == 401 || status == 403 {
                return Err(AiProviderError::Unauthorized(status));
            }
            if status == 429 {
                return Err(AiProviderError::RateLimited);
            }
            if !(200..=299).contains(&status) {
                return Err(AiProviderError::HttpError {
                    status,
                    detail: "provider error response".into(),
                });
            }

            let plain_text =
                extract_provider_completion_text(req.provider_format, raw_body.as_bytes())?;
            Ok(AiCompletionTransportResponse {
                http_status: status,
                plain_text,
            })
        }
    }
}

#[cfg(target_os = "linux")]
pub use linux_secret_service::LinuxSecretToolStore as UnixSecretStore;
#[cfg(target_os = "macos")]
pub use macos_keychain::MacosKeychainSecretStore as UnixSecretStore;
#[cfg(unix)]
pub use unix_http::UnixAiHttpClient;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_curl_config_payloads_and_rejects_newline_injection() {
        assert_eq!(
            escape_curl_config_quoted(r#"{"msg":"hello \"world\""}"#).unwrap(),
            r#"{\"msg\":\"hello \\\"world\\\"\"}"#
        );
        assert!(escape_curl_config_quoted("bad\nheader = \"evil\"").is_err());
    }
}
