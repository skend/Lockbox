//! Privileged helper for macOS.
//!
//! A one-time admin prompt installs this same binary as a root LaunchDaemon
//! (`/Library/PrivilegedHelperTools/org.lockbox.helper`). From then on, the
//! app sends hosts-file updates over a local Unix socket instead of triggering
//! an admin prompt on every change (apply, break start, break restore).
//!
//! Security model:
//! - The socket is owned root:admin with mode 0660 when possible, so only
//!   root/admin-group peers can even connect.
//! - Every connection is additionally validated: the peer must be root, in the
//!   admin group, or a Lockbox-named executable (checked via proc_pidpath).

use serde::{Deserialize, Serialize};
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::process::Command;
use std::time::Duration;

/// Command-line flag that switches the binary into helper-daemon mode.
pub const HELPER_FLAG: &str = "--lockbox-helper-server";
pub const HELPER_LABEL: &str = "org.lockbox.helper";
pub const HELPER_BINARY_PATH: &str = "/Library/PrivilegedHelperTools/org.lockbox.helper";
pub const HELPER_PLIST_PATH: &str = "/Library/LaunchDaemons/org.lockbox.helper.plist";
const DEFAULT_SOCKET_PATH: &str = "/var/run/org.lockbox.helper.sock";

fn socket_path() -> String {
    DEFAULT_SOCKET_PATH.to_string()
}

#[derive(Debug, Serialize, Deserialize)]
struct HelperRequest {
    action: String,
    #[serde(default)]
    content: Option<String>,
}

#[derive(Debug, Serialize, Deserialize, PartialEq)]
struct HelperResponse {
    ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

fn ok_response() -> HelperResponse {
    HelperResponse { ok: true, error: None }
}

fn err_response(message: impl Into<String>) -> HelperResponse {
    HelperResponse {
        ok: false,
        error: Some(message.into()),
    }
}

// ---------------------------------------------------------------------------
// Client (used by the app, running as the normal user)
// ---------------------------------------------------------------------------

/// Applies a full hosts-file update through the helper. Fails cleanly when the
/// helper isn't installed or unreachable, so callers can fall back to the
/// elevated path.
pub fn try_write_hosts_via_helper(content: &str) -> Result<(), String> {
    let response = request_over_socket(
        &socket_path(),
        HelperRequest {
            action: "write_hosts".to_string(),
            content: Some(content.to_string()),
        },
        5_000,
    )?;
    if response.ok {
        Ok(())
    } else {
        Err(response.error.unwrap_or_else(|| "Helper refused the request.".to_string()))
    }
}

fn request_over_socket(
    socket_path: &str,
    request: HelperRequest,
    timeout_ms: u64,
) -> Result<HelperResponse, String> {
    let mut stream =
        UnixStream::connect(socket_path).map_err(|e| format!("Helper socket unavailable: {}", e))?;
    let _ = stream.set_read_timeout(Some(Duration::from_millis(timeout_ms)));
    let _ = stream.set_write_timeout(Some(Duration::from_millis(timeout_ms)));

    let line = serde_json::to_string(&request)
        .map_err(|e| format!("Failed to encode helper request: {}", e))?;
    writeln!(stream, "{}", line).map_err(|e| format!("Failed to send helper request: {}", e))?;

    let mut reader = BufReader::new(stream);
    let mut response_line = String::new();
    reader
        .read_line(&mut response_line)
        .map_err(|e| format!("Failed to read helper response: {}", e))?;
    if response_line.is_empty() {
        return Err("Helper closed the connection without a response.".to_string());
    }
    serde_json::from_str(response_line.trim())
        .map_err(|e| format!("Invalid helper response: {}", e))
}

// ---------------------------------------------------------------------------
// Installer (runs inside the one-time elevated shell script)
// ---------------------------------------------------------------------------

/// The LaunchDaemon plist, as literal `\n`/`\t` escape sequences (no real
/// newlines) so it can be passed through `printf` in the single-line
/// elevated shell script. Must not contain `%` (printf format) or `'`
/// (shell quoting) characters.
pub fn helper_plist_text() -> String {
    let n = r"\n";
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>{n}\
<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">{n}\
<plist version=\"1.0\">{n}\
<dict>{n}\
\t<key>Label</key>{n}\
\t<string>{label}</string>{n}\
\t<key>ProgramArguments</key>{n}\
\t<array>{n}\
\t\t<string>{binary}</string>{n}\
\t\t<string>{flag}</string>{n}\
\t</array>{n}\
\t<key>RunAtLoad</key>{n}\
\t<true/>{n}\
\t<key>KeepAlive</key>{n}\
\t<true/>{n}\
</dict>{n}\
</plist>{n}",
        n = n,
        label = HELPER_LABEL,
        binary = HELPER_BINARY_PATH,
        flag = HELPER_FLAG,
    )
}

/// Builds the single-line elevated shell script used by the one-time admin
/// prompt: installs/refreshes the helper and LaunchDaemon, then performs the
/// requested hosts-file update (so the prompt is never wasted, even if the
/// helper install fails).
pub fn elevated_install_and_write_script(temp_hosts: &str, hosts_path: &str) -> String {
    let app_exe = std::env::current_exe()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();
    format!(
        "mkdir -p /Library/PrivilegedHelperTools && \
cp {app} {helper}.tmp && chmod 755 {helper}.tmp && chown root:wheel {helper}.tmp && mv -f {helper}.tmp {helper} && \
printf '{plist}' > {plist_path} && chown root:wheel {plist_path} && chmod 644 {plist_path} && \
(launchctl bootstrap system {plist_path} 2>/dev/null; launchctl kickstart -k system/{label}); \
cp {temp} {hosts} && chmod 644 {hosts} && dscacheutil -flushcache && killall -HUP mDNSResponder",
        app = crate::hosts::shell_escape(&app_exe),
        helper = HELPER_BINARY_PATH,
        plist = helper_plist_text(),
        plist_path = HELPER_PLIST_PATH,
        label = HELPER_LABEL,
        temp = crate::hosts::shell_escape(temp_hosts),
        hosts = crate::hosts::shell_escape(hosts_path),
    )
}

// ---------------------------------------------------------------------------
// Server (runs as root under launchd)
// ---------------------------------------------------------------------------

/// Runs the helper daemon on the production socket. Never returns.
pub fn run_helper_server() {
    run_server_on(DEFAULT_SOCKET_PATH, "/etc/hosts")
}

/// Runs the daemon loop: listens on `socket_path`, handles one JSON request
/// per connection, and writes `hosts_path` on `write_hosts` requests.
pub fn run_server_on(socket_path: &str, hosts_path: &str) {
    // Remove a stale socket left behind by a previous daemon.
    let _ = fs::remove_file(socket_path);
    let listener = match std::os::unix::net::UnixListener::bind(socket_path) {
        Ok(listener) => listener,
        Err(err) => {
            eprintln!("lockbox helper: failed to bind {}: {}", socket_path, err);
            std::process::exit(1);
        }
    };
    relax_socket_permissions(socket_path);
    eprintln!("lockbox helper: listening on {}", socket_path);

    for stream in listener.incoming() {
        if let Ok(stream) = stream {
            handle_connection(stream, hosts_path);
        }
    }
}

/// Root-owned socket: admin group when possible, otherwise world-writable
/// (safe because every connection is still peer-validated).
fn relax_socket_permissions(socket_path: &str) {
    let mode = if let Some(admin_gid) = admin_group_gid() {
        if let Some(c_path) = std::ffi::CString::new(socket_path).ok() {
            let chowned = unsafe { libc::chown(c_path.as_ptr(), 0, admin_gid) == 0 };
            if chowned {
                0o660
            } else {
                0o666
            }
        } else {
            0o666
        }
    } else {
        0o666
    };
    let _ = fs::set_permissions(socket_path, fs::Permissions::from_mode(mode));
}

fn handle_connection(stream: UnixStream, hosts_path: &str) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(10)));

    let response = if !peer_is_allowed(&stream) {
        err_response("Caller is not permitted to use the Lockbox helper.")
    } else {
        match read_request(&stream) {
            Ok(request) => process_request(request, hosts_path),
            Err(message) => err_response(message),
        }
    };

    let mut stream = stream;
    if let Ok(line) = serde_json::to_string(&response) {
        let _ = writeln!(stream, "{}", line);
    }
}

fn read_request(stream: &UnixStream) -> Result<HelperRequest, String> {
    let mut reader = BufReader::new(
        stream
            .try_clone()
            .map_err(|e| format!("Failed to clone connection: {}", e))?,
    );
    let mut line = String::new();
    reader
        .read_line(&mut line)
        .map_err(|e| format!("Failed to read request: {}", e))?;
    if line.trim().is_empty() {
        return Err("Empty request.".to_string());
    }
    serde_json::from_str(line.trim()).map_err(|e| format!("Invalid request: {}", e))
}

fn process_request(request: HelperRequest, hosts_path: &str) -> HelperResponse {
    match request.action.as_str() {
        "ping" => ok_response(),
        "write_hosts" => match request.content {
            Some(content) => write_hosts_as_root(&content, hosts_path),
            None => err_response("Missing hosts content."),
        },
        other => err_response(format!("Unknown action: {}", other)),
    }
}

fn write_hosts_as_root(content: &str, hosts_path: &str) -> HelperResponse {
    let temp_path = format!("{}.lockbox-tmp", hosts_path);
    let write = fs::write(&temp_path, content).and_then(|_| {
        fs::set_permissions(&temp_path, fs::Permissions::from_mode(0o644))
            .and_then(|_| fs::rename(&temp_path, hosts_path))
    });
    if let Err(err) = write {
        let _ = fs::remove_file(&temp_path);
        return err_response(format!("Failed to update hosts file: {}", err));
    }
    flush_dns();
    ok_response()
}

fn flush_dns() {
    let _ = Command::new("/usr/bin/dscacheutil").arg("-flushcache").output();
    // Best-effort: mDNSResponder notices hosts changes on its own as well.
    let _ = Command::new("/usr/bin/killall")
        .arg("-HUP")
        .arg("mDNSResponder")
        .output();
}

// ---------------------------------------------------------------------------
// Peer validation
// ---------------------------------------------------------------------------

fn peer_is_allowed(stream: &UnixStream) -> bool {
    use std::os::fd::AsRawFd;
    let fd = stream.as_raw_fd();
    unsafe {
        let mut uid: libc::uid_t = 0;
        let mut gid: libc::gid_t = 0;
        if libc::getpeereid(fd, &mut uid, &mut gid) == 0 {
            if uid == 0 {
                return true;
            }
            if let Some(admin_gid) = admin_group_gid() {
                if gid == admin_gid {
                    return true;
                }
            }
        }
        if let Some(path) = peer_executable_path(peer_pid(fd)) {
            if let Some(name) = Path::new(&path).file_name() {
                let name = name.to_string_lossy().to_lowercase();
                if name.starts_with("lockbox") || name.starts_with("org.lockbox") {
                    return true;
                }
            }
        }
    }
    false
}

fn admin_group_gid() -> Option<libc::gid_t> {
    unsafe {
        let group = libc::getgrnam(b"admin\0".as_ptr() as *const libc::c_char);
        if group.is_null() {
            None
        } else {
            Some((*group).gr_gid)
        }
    }
}

const SOL_LOCAL: libc::c_int = 0;
const LOCAL_PEEREID: libc::c_int = 3;

#[repr(C)]
struct UnpCbid {
    pid: libc::pid_t,
    euid: libc::uid_t,
    egid: libc::gid_t,
}

/// Peer PID via getsockopt(LOCAL_PEEREID), macOS-only.
unsafe fn peer_pid(fd: libc::c_int) -> Option<libc::pid_t> {
    let mut cred = UnpCbid {
        pid: 0,
        euid: 0,
        egid: 0,
    };
    let mut len: libc::socklen_t = std::mem::size_of::<UnpCbid>() as libc::socklen_t;
    let result = libc::getsockopt(
        fd,
        SOL_LOCAL,
        LOCAL_PEEREID,
        &mut cred as *mut UnpCbid as *mut libc::c_void,
        &mut len,
    );
    if result == 0 {
        Some(cred.pid)
    } else {
        None
    }
}

extern "C" {
    fn proc_pidpath(pid: libc::pid_t, buffer: *mut libc::c_char, size: libc::c_uint)
        -> libc::c_int;
}

fn peer_executable_path(pid: Option<libc::pid_t>) -> Option<String> {
    let pid = pid?;
    const PROC_PIDPATHINFO_MAXSIZE: usize = 4096;
    let mut buffer = vec![0i8; PROC_PIDPATHINFO_MAXSIZE];
    let len = unsafe {
        proc_pidpath(
            pid,
            buffer.as_mut_ptr(),
            PROC_PIDPATHINFO_MAXSIZE as libc::c_uint,
        )
    };
    if len <= 0 {
        return None;
    }
    let bytes: Vec<u8> = buffer[..len as usize].iter().map(|&c| c as u8).collect();
    String::from_utf8(bytes).ok()
}

// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use std::thread;
    use std::time::Instant;

    #[test]
    fn plist_references_helper_paths_and_is_printf_safe() {
        let plist = helper_plist_text();
        assert!(plist.contains(HELPER_BINARY_PATH));
        assert!(plist.contains(HELPER_FLAG));
        assert!(plist.contains("<key>KeepAlive</key>"));
        assert!(plist.contains("<true/>"));
        assert!(!plist.contains('%'), "printf format must not contain %");
        assert!(!plist.contains('\''), "shell quoting must not contain '");
    }

    #[test]
    fn elevated_script_installs_helper_and_writes_hosts() {
        let script = elevated_install_and_write_script("/tmp/lb-hosts.tmp", "/etc/hosts");
        assert!(script.contains("launchctl bootstrap system"));
        assert!(script.contains("launchctl kickstart -k system/org.lockbox.helper"));
        assert!(script.contains(HELPER_BINARY_PATH));
        assert!(script.contains(HELPER_PLIST_PATH));
        // The hosts write must still happen even if the install chain breaks.
        assert!(script.contains("; cp '/tmp/lb-hosts.tmp' '/etc/hosts'"));
        assert!(!script.contains('%'), "printf format must not contain %");
    }

    #[test]
    fn helper_roundtrip_writes_hosts_and_pings() {
        let dir = std::env::temp_dir().join(format!("lockbox-helper-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("failed to create temp dir");
        let socket_path = dir.join("test.sock").to_string_lossy().into_owned();
        let hosts_path = dir.join("hosts").to_string_lossy().into_owned();
        fs::write(&hosts_path, "original\n").expect("failed to seed hosts file");

        let server_socket = socket_path.clone();
        let server_hosts = hosts_path.clone();
        thread::spawn(move || run_server_on(&server_socket, &server_hosts));

        let started = Instant::now();
        while !Path::new(&socket_path).exists() {
            assert!(
                started.elapsed() < Duration::from_secs(5),
                "helper socket never appeared"
            );
            thread::sleep(Duration::from_millis(20));
        }

        // ping
        let ping = request_over_socket(
            &socket_path,
            HelperRequest {
                action: "ping".to_string(),
                content: None,
            },
            5_000,
        )
        .expect("ping should succeed");
        assert!(ping.ok);

        // write_hosts
        let content = "0.0.0.0 example.com\n0.0.0.0 www.example.com\n";
        let response = request_over_socket(
            &socket_path,
            HelperRequest {
                action: "write_hosts".to_string(),
                content: Some(content.to_string()),
            },
            5_000,
        )
        .expect("write_hosts should succeed");
        assert!(response.ok, "unexpected error: {:?}", response.error);
        assert_eq!(fs::read_to_string(&hosts_path).unwrap(), content);

        // unknown actions are rejected
        let response = request_over_socket(
            &socket_path,
            HelperRequest {
                action: "rm_rf".to_string(),
                content: None,
            },
            5_000,
        )
        .expect("request should get a response");
        assert!(!response.ok);
    }
}
