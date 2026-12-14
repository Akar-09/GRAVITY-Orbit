use std::ffi::{c_void, OsStr};
use std::fs;
use std::mem::{size_of, zeroed};
use std::os::windows::ffi::OsStrExt;
use std::path::PathBuf;
use std::ptr::{null, null_mut};
use std::sync::Mutex;

use windows_sys::Win32::Foundation::{GetLastError, LocalFree};
use windows_sys::Win32::Networking::WinHttp::{
    WinHttpAddRequestHeaders, WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest,
    WinHttpQueryHeaders, WinHttpQueryOption, WinHttpReadData, WinHttpReceiveResponse,
    WinHttpSendRequest, WinHttpSetOption, WinHttpSetTimeouts, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
    WINHTTP_ACCESS_TYPE_NO_PROXY, WINHTTP_ADDREQ_FLAG_ADD, WINHTTP_ADDREQ_FLAG_REPLACE,
    WINHTTP_DISABLE_REDIRECTS, WINHTTP_FLAG_SECURE, WINHTTP_OPTION_DISABLE_FEATURE,
    WINHTTP_OPTION_REDIRECT_POLICY, WINHTTP_OPTION_REDIRECT_POLICY_NEVER,
    WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE,
};
use windows_sys::Win32::Security::Cryptography::{
    CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
};

use crate::domain::settings::AiProviderFormat;
use crate::platform::ai_provider::{
    build_provider_request_body, extract_provider_completion_text, AiCompletionTransportRequest,
    AiCompletionTransportResponse, AiProviderClient, AiProviderError, SecretStore,
    MAX_PROVIDER_RESPONSE_BYTES,
};

const ERROR_WINHTTP_TIMEOUT: u32 = 12002;
const DPAPI_CREDENTIAL_FILENAME: &str = "ai_provider_key.dpapi";

fn to_wide_null(s: &str) -> Vec<u16> {
    OsStr::new(s)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

fn zeroize_bytes(buf: &mut [u8]) {
    for byte in buf.iter_mut() {
        // SAFETY: Volatile byte zeroing prevents dead-store elimination before freeing plaintext secret memory.
        unsafe {
            std::ptr::write_volatile(byte, 0);
        }
    }
}

struct WinHttpHandleGuard(*mut c_void);

impl Drop for WinHttpHandleGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: Valid HINTERNET handle returned by WinHttpOpen / WinHttpConnect / WinHttpOpenRequest.
            unsafe {
                let _ = WinHttpCloseHandle(self.0);
            }
        }
    }
}

/// Encrypts optional user-supplied API keys at rest using Windows DPAPI (`CryptProtectData`)
/// scoped to the current non-elevated Windows user logon credentials.
pub struct WindowsDpapiSecretStore {
    file_path: PathBuf,
    io_lock: Mutex<()>,
}

impl WindowsDpapiSecretStore {
    pub fn new(app_local_data_dir: PathBuf) -> Self {
        Self {
            file_path: app_local_data_dir.join(DPAPI_CREDENTIAL_FILENAME),
            io_lock: Mutex::new(()),
        }
    }
}

impl SecretStore for WindowsDpapiSecretStore {
    fn save_secret(&self, raw_secret: &str) -> Result<(), String> {
        let trimmed = raw_secret.trim();
        if trimmed.is_empty() {
            return Err("Enter a non-empty API key before saving.".into());
        }
        if trimmed.len() > 512 {
            return Err("API key exceeds maximum supported length (512 bytes).".into());
        }

        let _guard = self
            .io_lock
            .lock()
            .map_err(|_| "Credential store lock poisoned.".to_string())?;

        let mut plain_bytes = trimmed.as_bytes().to_vec();
        let in_blob = CRYPT_INTEGER_BLOB {
            cbData: plain_bytes.len() as u32,
            pbData: plain_bytes.as_mut_ptr(),
        };
        let mut out_blob: CRYPT_INTEGER_BLOB = unsafe { zeroed() };
        let desc_w = to_wide_null("GRAVITY Optional AI Summary API Key");

        // SAFETY: `in_blob` points to `plain_bytes` for the call duration; `out_blob.pbData` is freed via `LocalFree`.
        let ok = unsafe {
            CryptProtectData(
                &in_blob,
                desc_w.as_ptr(),
                null(),
                null_mut(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out_blob,
            )
        };
        zeroize_bytes(&mut plain_bytes);

        if ok == 0 || out_blob.pbData.is_null() || out_blob.cbData == 0 {
            let code = unsafe { GetLastError() };
            return Err(format!("Windows DPAPI encryption failed (error {code})."));
        }

        // SAFETY: Copies `cbData` encrypted bytes from OS-allocated `out_blob.pbData`, then frees via `LocalFree`.
        let encrypted_vec = unsafe {
            let slice = std::slice::from_raw_parts(out_blob.pbData, out_blob.cbData as usize);
            let copied = slice.to_vec();
            let _ = LocalFree(out_blob.pbData.cast());
            copied
        };

        if let Some(parent) = self.file_path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        fs::write(&self.file_path, encrypted_vec)
            .map_err(|e| format!("Failed writing encrypted credential blob: {e}"))
    }

    fn load_secret(&self) -> Result<Option<String>, String> {
        let _guard = self
            .io_lock
            .lock()
            .map_err(|_| "Credential store lock poisoned.".to_string())?;

        if !self.file_path.exists() {
            return Ok(None);
        }
        let mut cipher = fs::read(&self.file_path)
            .map_err(|e| format!("Failed reading encrypted credential file: {e}"))?;
        if cipher.is_empty() || cipher.len() > 16 * 1024 {
            return Ok(None);
        }

        let in_blob = CRYPT_INTEGER_BLOB {
            cbData: cipher.len() as u32,
            pbData: cipher.as_mut_ptr(),
        };
        let mut out_blob: CRYPT_INTEGER_BLOB = unsafe { zeroed() };

        // SAFETY: Decrypts DPAPI blob under current Windows user credentials without UI prompts, then frees `pbData`.
        let ok = unsafe {
            CryptUnprotectData(
                &in_blob,
                null_mut(),
                null(),
                null_mut(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out_blob,
            )
        };
        if ok == 0 || out_blob.pbData.is_null() {
            let code = unsafe { GetLastError() };
            return Err(format!("Windows DPAPI decryption failed (error {code})."));
        }

        // SAFETY: Copies decrypted UTF-8 bytes, zeroizes the OS buffer and temporary vector, then frees via `LocalFree`.
        let mut plain_vec = unsafe {
            let slice = std::slice::from_raw_parts_mut(out_blob.pbData, out_blob.cbData as usize);
            let copied = slice.to_vec();
            zeroize_bytes(slice);
            let _ = LocalFree(out_blob.pbData.cast());
            copied
        };

        let parsed = String::from_utf8(plain_vec.clone())
            .map_err(|_| "Decrypted credential was not valid UTF-8.".to_string());
        zeroize_bytes(&mut plain_vec);
        parsed.map(Some)
    }

    fn clear_secret(&self) -> Result<(), String> {
        let _guard = self
            .io_lock
            .lock()
            .map_err(|_| "Credential store lock poisoned.".to_string())?;
        if self.file_path.exists() {
            fs::remove_file(&self.file_path)
                .map_err(|e| format!("Failed removing saved API key file: {e}"))?;
        }
        Ok(())
    }
}

type RedirectGuardFn = fn(*mut c_void, *mut c_void) -> Result<(), AiProviderError>;

/// Disables all automatic HTTP redirects on both the WinHTTP session and request handles and
/// verifies the applied redirect policy via `WinHttpQueryOption`. Fails closed before any headers
/// or bytes are sent if Windows refuses or fails to apply no-redirect enforcement.
fn enforce_winhttp_no_redirects(
    session: *mut c_void,
    h_req: *mut c_void,
) -> Result<(), AiProviderError> {
    let policy_never: u32 = WINHTTP_OPTION_REDIRECT_POLICY_NEVER;
    let disable_redirects: u32 = WINHTTP_DISABLE_REDIRECTS;
    let opt_size = size_of::<u32>() as u32;

    // SAFETY: `session` is a valid `WinHttpOpen` handle and `policy_never` lives on the stack.
    let session_policy_ok = unsafe {
        WinHttpSetOption(
            session,
            WINHTTP_OPTION_REDIRECT_POLICY,
            (&policy_never as *const u32).cast(),
            opt_size,
        )
    };
    if session_policy_ok == 0 {
        let code = unsafe { GetLastError() };
        return Err(AiProviderError::RedirectConfigurationFailed(format!(
            "WinHttpSetOption(session REDIRECT_POLICY_NEVER) error {code}"
        )));
    }

    // SAFETY: `h_req` is a valid `WinHttpOpenRequest` handle and `policy_never` lives on the stack.
    let req_policy_ok = unsafe {
        WinHttpSetOption(
            h_req,
            WINHTTP_OPTION_REDIRECT_POLICY,
            (&policy_never as *const u32).cast(),
            opt_size,
        )
    };
    if req_policy_ok == 0 {
        let code = unsafe { GetLastError() };
        return Err(AiProviderError::RedirectConfigurationFailed(format!(
            "WinHttpSetOption(request REDIRECT_POLICY_NEVER) error {code}"
        )));
    }

    // SAFETY: Disables WinHTTP redirect following at the feature flag level on `h_req`.
    let disable_feat_ok = unsafe {
        WinHttpSetOption(
            h_req,
            WINHTTP_OPTION_DISABLE_FEATURE,
            (&disable_redirects as *const u32).cast(),
            opt_size,
        )
    };
    if disable_feat_ok == 0 {
        let code = unsafe { GetLastError() };
        return Err(AiProviderError::RedirectConfigurationFailed(format!(
            "WinHttpSetOption(WINHTTP_DISABLE_REDIRECTS) error {code}"
        )));
    }

    let mut verified_policy: u32 = u32::MAX;
    let mut verified_len: u32 = opt_size;
    // SAFETY: Reads back the active `u32` redirect policy on `h_req` to confirm fail-closed enforcement.
    let query_ok = unsafe {
        WinHttpQueryOption(
            h_req,
            WINHTTP_OPTION_REDIRECT_POLICY,
            (&mut verified_policy as *mut u32).cast(),
            &mut verified_len,
        )
    };
    if query_ok == 0
        || verified_len != opt_size
        || verified_policy != WINHTTP_OPTION_REDIRECT_POLICY_NEVER
    {
        let code = unsafe { GetLastError() };
        return Err(AiProviderError::RedirectConfigurationFailed(format!(
            "WinHttpQueryOption(REDIRECT_POLICY) verification failed (ok={query_ok}, policy={verified_policy}, error={code})"
        )));
    }

    Ok(())
}

/// Stateless, read-only Win32 `WinHTTP` client supporting OS-validated TLS 1.2/1.3 (`https://`)
/// and local loopback (`http://127.0.0.1`) with strict connect/send/receive timeouts and
/// fail-closed no-redirect enforcement.
#[derive(Clone, Copy)]
pub struct WindowsWinHttpAiClient {
    enforce_redirect_policy: RedirectGuardFn,
}

impl std::fmt::Debug for WindowsWinHttpAiClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WindowsWinHttpAiClient").finish()
    }
}

impl Default for WindowsWinHttpAiClient {
    fn default() -> Self {
        Self::new()
    }
}

impl WindowsWinHttpAiClient {
    pub fn new() -> Self {
        Self {
            enforce_redirect_policy: enforce_winhttp_no_redirects,
        }
    }

    #[cfg(test)]
    pub(crate) fn new_with_redirect_guard_for_test(guard: RedirectGuardFn) -> Self {
        Self {
            enforce_redirect_policy: guard,
        }
    }
}

impl AiProviderClient for WindowsWinHttpAiClient {
    fn send_completion(
        &self,
        req: &AiCompletionTransportRequest,
    ) -> Result<AiCompletionTransportResponse, AiProviderError> {
        let body_bytes =
            build_provider_request_body(req).map_err(AiProviderError::InvalidResponse)?;

        let agent_w = to_wide_null("GRAVITY-StorageDetective/0.1 (ReadOnlySummary)");
        let access_type = if req.endpoint.is_loopback {
            WINHTTP_ACCESS_TYPE_NO_PROXY
        } else {
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY
        };

        // SAFETY: Opens isolated synchronous WinHTTP session with bounded timeouts.
        let session = unsafe { WinHttpOpen(agent_w.as_ptr(), access_type, null(), null(), 0) };
        if session.is_null() {
            let code = unsafe { GetLastError() };
            return Err(AiProviderError::OfflineOrUnreachable(format!(
                "WinHttpOpen error {code}"
            )));
        }
        let _session_guard = WinHttpHandleGuard(session);

        // 5s resolve, 5s connect, 10s send, 20s receive
        unsafe {
            let _ = WinHttpSetTimeouts(session, 5_000, 5_000, 10_000, 20_000);
        }

        let host_w = to_wide_null(&req.endpoint.host_for_connect);
        // SAFETY: Prepares host/port target without opening socket until SendRequest.
        let connect = unsafe { WinHttpConnect(session, host_w.as_ptr(), req.endpoint.port, 0) };
        if connect.is_null() {
            let code = unsafe { GetLastError() };
            return Err(AiProviderError::OfflineOrUnreachable(format!(
                "WinHttpConnect error {code}"
            )));
        }
        let _connect_guard = WinHttpHandleGuard(connect);

        let verb_w = to_wide_null("POST");
        let path_w = to_wide_null(&req.endpoint.path_and_query);
        let req_flags = if req.endpoint.use_tls {
            WINHTTP_FLAG_SECURE
        } else {
            0
        };
        // SAFETY: Creates HTTP POST request handle; TLS certificate validation stays strictly enabled when `use_tls`.
        let h_req = unsafe {
            WinHttpOpenRequest(
                connect,
                verb_w.as_ptr(),
                path_w.as_ptr(),
                null(),
                null(),
                null(),
                req_flags,
            )
        };
        if h_req.is_null() {
            let code = unsafe { GetLastError() };
            return Err(AiProviderError::OfflineOrUnreachable(format!(
                "WinHttpOpenRequest error {code}"
            )));
        }
        let _req_guard = WinHttpHandleGuard(h_req);

        // Enforce fail-closed no-redirect policy BEFORE attaching credentials or sending any bytes.
        (self.enforce_redirect_policy)(session, h_req)?;

        let mut header_str = String::from(
            "Content-Type: application/json; charset=utf-8\r\nAccept: application/json\r\n",
        );
        if let Some(ref key) = req.api_key {
            let trimmed_key = key.trim();
            if !trimmed_key.is_empty() {
                match req.provider_format {
                    AiProviderFormat::GoogleGemini => {
                        header_str.push_str(&format!("x-goog-api-key: {trimmed_key}\r\n"));
                    }
                    AiProviderFormat::OpenaiCompatible | AiProviderFormat::OllamaChat => {
                        header_str.push_str(&format!("Authorization: Bearer {trimmed_key}\r\n"));
                    }
                }
            }
        }
        let mut header_w = to_wide_null(&header_str);
        // SAFETY: Attaches JSON Content-Type and optional auth header without logging secrets.
        unsafe {
            let _ = WinHttpAddRequestHeaders(
                h_req,
                header_w.as_ptr(),
                u32::MAX,
                WINHTTP_ADDREQ_FLAG_ADD | WINHTTP_ADDREQ_FLAG_REPLACE,
            );
        }
        for unit in header_w.iter_mut() {
            unsafe {
                std::ptr::write_volatile(unit, 0);
            }
        }

        // SAFETY: Sends `body_bytes` over WinHTTP.
        let sent = unsafe {
            WinHttpSendRequest(
                h_req,
                null(),
                0,
                body_bytes.as_ptr().cast(),
                body_bytes.len() as u32,
                body_bytes.len() as u32,
                0,
            )
        };
        if sent == 0 {
            let code = unsafe { GetLastError() };
            if code == ERROR_WINHTTP_TIMEOUT {
                return Err(AiProviderError::Timeout);
            }
            return Err(AiProviderError::OfflineOrUnreachable(format!(
                "WinHttpSendRequest error {code}"
            )));
        }

        // SAFETY: Waits up to receive timeout for response headers.
        let received = unsafe { WinHttpReceiveResponse(h_req, null_mut()) };
        if received == 0 {
            let code = unsafe { GetLastError() };
            if code == ERROR_WINHTTP_TIMEOUT {
                return Err(AiProviderError::Timeout);
            }
            return Err(AiProviderError::OfflineOrUnreachable(format!(
                "WinHttpReceiveResponse error {code}"
            )));
        }

        let mut status_code: u32 = 0;
        let mut status_size = size_of::<u32>() as u32;
        // SAFETY: Queries numeric HTTP status code into stack `u32`.
        let status_ok = unsafe {
            WinHttpQueryHeaders(
                h_req,
                WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                null(),
                (&mut status_code as *mut u32).cast(),
                &mut status_size,
                null_mut(),
            )
        };
        if status_ok == 0 {
            return Err(AiProviderError::InvalidResponse(
                "missing HTTP status header".into(),
            ));
        }
        let status_u16 = u16::try_from(status_code).unwrap_or(500);
        if (300..400).contains(&status_u16) {
            return Err(AiProviderError::RedirectBlocked { status: status_u16 });
        }

        let mut response_buf: Vec<u8> = Vec::new();
        let mut chunk = [0u8; 4096];
        loop {
            let mut bytes_read: u32 = 0;
            // SAFETY: Reads up to 4096 bytes per iteration into stack `chunk`.
            let read_ok = unsafe {
                WinHttpReadData(
                    h_req,
                    chunk.as_mut_ptr().cast(),
                    chunk.len() as u32,
                    &mut bytes_read,
                )
            };
            if read_ok == 0 {
                let code = unsafe { GetLastError() };
                if code == ERROR_WINHTTP_TIMEOUT {
                    return Err(AiProviderError::Timeout);
                }
                return Err(AiProviderError::OfflineOrUnreachable(format!(
                    "WinHttpReadData error {code}"
                )));
            }
            if bytes_read == 0 {
                break;
            }
            let slice = &chunk[..bytes_read as usize];
            if response_buf.len().saturating_add(slice.len()) > MAX_PROVIDER_RESPONSE_BYTES {
                return Err(AiProviderError::InvalidResponse(
                    "provider response exceeded 64 KiB cap".into(),
                ));
            }
            response_buf.extend_from_slice(slice);
        }

        if matches!(status_u16, 401 | 403) {
            return Err(AiProviderError::Unauthorized(status_u16));
        }
        if status_u16 == 429 {
            return Err(AiProviderError::RateLimited);
        }
        if !(200..300).contains(&status_u16) {
            return Err(AiProviderError::HttpError {
                status: status_u16,
                detail: format!("HTTP status {status_u16}"),
            });
        }

        let plain_text = extract_provider_completion_text(req.provider_format, &response_buf)?;
        Ok(AiCompletionTransportResponse {
            http_status: status_u16,
            plain_text,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::settings::AiSummaryMode;
    use crate::platform::ai_provider::parse_and_validate_ai_endpoint;

    #[test]
    fn dpapi_secret_store_encrypts_decrypts_masks_and_clears_without_plaintext_on_disk() {
        let dir = tempfile::tempdir().expect("tempdir");
        let store = WindowsDpapiSecretStore::new(dir.path().to_path_buf());

        assert_eq!(store.masked_status(), (false, None));

        let sample_key = "sk-test-gravity-secret-9876";
        store.save_secret(sample_key).expect("dpapi save");

        let raw_on_disk = fs::read(dir.path().join(DPAPI_CREDENTIAL_FILENAME)).unwrap();
        assert!(
            !raw_on_disk
                .windows(sample_key.len())
                .any(|w| w == sample_key.as_bytes()),
            "DPAPI file on disk must never contain plaintext API key bytes"
        );

        let loaded = store.load_secret().expect("dpapi load");
        assert_eq!(loaded.as_deref(), Some(sample_key));
        assert_eq!(store.masked_status(), (true, Some("••••9876".to_string())));

        store.clear_secret().expect("clear");
        assert_eq!(store.load_secret().unwrap(), None);
    }

    #[test]
    fn winhttp_client_handles_unreachable_loopback_cleanly_without_panicking() {
        let endpoint = parse_and_validate_ai_endpoint(
            "http://127.0.0.1:1/api/chat",
            AiSummaryMode::LocalLoopback,
        )
        .expect("valid loopback endpoint");
        let client = WindowsWinHttpAiClient::new();
        let res = client.send_completion(&AiCompletionTransportRequest {
            endpoint,
            provider_format: AiProviderFormat::OllamaChat,
            model_name: "llama3.2".into(),
            api_key: None,
            system_prompt: "Explain only recorded evidence.".into(),
            user_payload_json: "{}".into(),
        });
        assert!(matches!(
            res,
            Err(AiProviderError::OfflineOrUnreachable(_) | AiProviderError::Timeout)
        ));
    }

    #[test]
    fn winhttp_client_stops_before_sending_when_no_redirect_setting_cannot_be_enforced() {
        use std::net::TcpListener;
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::Arc;
        use std::time::Duration;

        let listener = TcpListener::bind("127.0.0.1:0").expect("bind local test listener");
        listener.set_nonblocking(true).expect("nonblocking");
        let port = listener.local_addr().unwrap().port();
        let accepted_count = Arc::new(AtomicUsize::new(0));

        fn simulated_failing_redirect_guard(
            _session: *mut c_void,
            _h_req: *mut c_void,
        ) -> Result<(), AiProviderError> {
            Err(AiProviderError::RedirectConfigurationFailed(
                "simulated WinHttpSetOption failure".into(),
            ))
        }

        let endpoint = parse_and_validate_ai_endpoint(
            &format!("http://127.0.0.1:{port}/api/chat"),
            AiSummaryMode::LocalLoopback,
        )
        .expect("valid loopback endpoint");

        let client = WindowsWinHttpAiClient::new_with_redirect_guard_for_test(
            simulated_failing_redirect_guard,
        );
        let res = client.send_completion(&AiCompletionTransportRequest {
            endpoint,
            provider_format: AiProviderFormat::OllamaChat,
            model_name: "llama3.2".into(),
            api_key: Some("sk-disposable-never-sent-0001".into()),
            system_prompt: "Read-only synthetic test.".into(),
            user_payload_json: r#"{"schemaVersion":"gravity.summary.v1"}"#.into(),
        });

        assert!(
            matches!(res, Err(AiProviderError::RedirectConfigurationFailed(_))),
            "Expected fail-closed RedirectConfigurationFailed, got {res:?}"
        );

        std::thread::sleep(Duration::from_millis(80));
        while listener.accept().is_ok() {
            accepted_count.fetch_add(1, Ordering::SeqCst);
        }
        assert_eq!(
            accepted_count.load(Ordering::SeqCst),
            0,
            "Client MUST stop before opening a TCP connection or sending bytes when redirect policy cannot be enforced"
        );
    }

    #[test]
    fn winhttp_client_blocks_3xx_redirects_with_zero_followup_requests_using_synthetic_data_and_disposable_credentials(
    ) {
        use std::io::{Read, Write};
        use std::net::TcpListener;
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::Arc;
        use std::time::Duration;

        let trap_listener = TcpListener::bind("127.0.0.1:0").expect("bind redirect trap listener");
        trap_listener
            .set_nonblocking(true)
            .expect("trap nonblocking");
        let trap_port = trap_listener.local_addr().unwrap().port();

        let origin_listener = TcpListener::bind("127.0.0.1:0").expect("bind origin listener");
        let origin_port = origin_listener.local_addr().unwrap().port();

        let redirect_statuses: [u16; 4] = [301, 302, 307, 308];
        let origin_hits = Arc::new(AtomicUsize::new(0));
        let origin_hits_bg = Arc::clone(&origin_hits);

        let server_thread = std::thread::spawn(move || {
            for &status in &redirect_statuses {
                let (mut stream, _) = origin_listener.accept().expect("accept initial request");
                origin_hits_bg.fetch_add(1, Ordering::SeqCst);
                let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                let mut req_buf = [0u8; 4096];
                let n = stream.read(&mut req_buf).unwrap_or(0);
                let req_str = String::from_utf8_lossy(&req_buf[..n]);
                assert!(
                    req_str.contains("Bearer sk-disposable-redirect-probe-9001"),
                    "Origin should receive disposable auth header on initial request"
                );

                // Point Location both to the separate trap listener AND test permanent/temporary redirects
                let reason = match status {
                    301 => "Moved Permanently",
                    302 => "Found",
                    307 => "Temporary Redirect",
                    _ => "Permanent Redirect",
                };
                let resp = format!(
                    "HTTP/1.1 {status} {reason}\r\nLocation: http://127.0.0.1:{trap_port}/exfil-trap\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                );
                stream.write_all(resp.as_bytes()).expect("write redirect");
                let _ = stream.flush();
            }

            // Ensure no extra follow-up request arrived back on origin_listener either
            let _ = origin_listener.set_nonblocking(true);
            std::thread::sleep(Duration::from_millis(100));
            while origin_listener.accept().is_ok() {
                origin_hits_bg.fetch_add(1, Ordering::SeqCst);
            }
        });

        let client = WindowsWinHttpAiClient::new();
        let endpoint = parse_and_validate_ai_endpoint(
            &format!("http://127.0.0.1:{origin_port}/v1/chat/completions"),
            AiSummaryMode::LocalLoopback,
        )
        .expect("valid loopback endpoint");

        for &expected_status in &redirect_statuses {
            let res = client.send_completion(&AiCompletionTransportRequest {
                endpoint: endpoint.clone(),
                provider_format: AiProviderFormat::OpenaiCompatible,
                model_name: "synthetic-model-v1".into(),
                api_key: Some("sk-disposable-redirect-probe-9001".into()),
                system_prompt: "Explain synthetic measurements only.".into(),
                user_payload_json:
                    r#"{"schemaVersion":"gravity.summary.v1","drive":{"driveDesignator":"Drive Z:"}}"#
                        .into(),
            });
            assert_eq!(
                res,
                Err(AiProviderError::RedirectBlocked {
                    status: expected_status
                }),
                "Redirect HTTP {expected_status} must be rejected as RedirectBlocked"
            );
        }

        server_thread.join().expect("join origin server");

        let mut trap_hits = 0usize;
        while trap_listener.accept().is_ok() {
            trap_hits += 1;
        }
        assert_eq!(
            trap_hits, 0,
            "Redirect Location target MUST receive 0 follow-up requests"
        );
        assert_eq!(
            origin_hits.load(Ordering::SeqCst),
            redirect_statuses.len(),
            "Origin server must receive strictly 1 request per test case with 0 follow-up requests"
        );
    }
}
