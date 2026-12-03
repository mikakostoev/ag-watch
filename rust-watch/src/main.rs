//! Energy-efficient, event-driven re-patcher for Antigravity 2.0.
//!
//! Antigravity self-updates via electron-updater, replacing the `language_server`
//! binary with a fresh (unpatched) one and silently losing the region bypass.
//!
//! This tool fixes that **by fact of update, not by timer**: it blocks in a
//! `kqueue` `EVFILT_VNODE` call so the kernel wakes the process *only* when the
//! watched file actually changes. No polling loop, ~0% CPU while idle, and a
//! single small native binary with no interpreter/venv.
//!
//! On each wake it is idempotent: if already patched it does nothing; if the
//! binary became unpatched it re-applies the exact same machine-code patch the
//! Python patcher uses (arm64 + x86-64), backs up the original, and re-signs the
//! `.app` ad-hoc on macOS (required on Apple Silicon, otherwise SIGKILL).
//!
//! Usage:
//!   ag-watch [<path-to-app-or-binary>] [once]
//!
//!   - With no `once`, it patches once then blocks in kqueue until the binary
//!     changes again (event-driven daemon; ~0% CPU while idle).
//!   - With `once`, it patches (if needed) and exits — handy for launchd's
//!     `WatchPaths` (`RunAtLoad` no-op) or cron/manual invocation.

use std::ffi::CString;
use std::fs;
use std::io::Write;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::SystemTime;

// ---------------------------------------------------------------------------
// Patch signatures (byte-for-byte equivalent of patcher/manager/patcher.py).
// ---------------------------------------------------------------------------

/// arm64 fix (8 bytes): `mov w3,#1 ; strb w3,[x0,#8]`.
fn arm64_fix() -> Vec<u8> {
    vec![0x23, 0x00, 0x80, 0x52, 0x03, 0x20, 0x00, 0x39]
}

/// x86-64 fix (6 bytes): `mov byte[rax+8],1 ; nop*2`.
fn x64_fix() -> Vec<u8> {
    vec![0xc6, 0x40, 0x08, 0x01, 0x90, 0x90]
}

/// Faithful arm64 gate matcher. Scans the *entire* binary (the gate is at a
/// fixed-but-arbitrary offset, not necessarily 0).
///
/// Unpatched signature (regex):
///   `\x03\x20\x40\x39 [\x03\x23\x43\x63\x83\xa3\xc3\xe3] .. \x36 (?:....){1,2} \x03\x10\x06\xa9`
///   = `ldrb w3,[x0,#8] ; tbz w3,#0,skip ; (1..2 setup insns) ; stp x3,x4,[x0,#0x60]`
///
/// Patched signature:
///   `\x23\x00\x80\x52\x03\x20\x00\x39 (?:....){1,2} \x03\x10\x06\xa9`
///   = `mov w3,#1 ; strb w3,[x0,#8] ; (setup) ; stp`
///
/// Returns `Some((offset, is_patched))`; `offset` is where the fix is written.
fn match_arm64(data: &[u8]) -> Option<(usize, bool)> {
    let tbz_first: [u8; 8] = [0x03, 0x23, 0x43, 0x63, 0x83, 0xa3, 0xc3, 0xe3];
    let stp = [0x03, 0x10, 0x06, 0xa9];

    let mut pos = 0usize;
    while pos + 8 <= data.len() {
        // Already patched prefix: mov w3,#1 ; strb w3,[x0,#8]
        let patched_prefix = [0x23, 0x00, 0x80, 0x52, 0x03, 0x20, 0x00, 0x39];
        if data[pos..pos + 8] == patched_prefix {
            for setup_len in [4usize, 8usize] {
                let stp_at = pos + 8 + setup_len;
                if data.len() >= stp_at + 4 && data[stp_at..stp_at + 4] == stp {
                    return Some((pos, true));
                }
            }
        }
        // Unpatched: ldrb w3,[x0,#8] ; tbz w3,#0,skip
        if data[pos..pos + 4] == [0x03, 0x20, 0x40, 0x39] {
            if tbz_first.contains(&data[pos + 4]) && data[pos + 7] == 0x36 {
                for setup_len in [4usize, 8usize] {
                    let stp_at = pos + 8 + setup_len;
                    if data.len() >= stp_at + 4 && data[stp_at..stp_at + 4] == stp {
                        return Some((pos, false));
                    }
                }
            }
        }
        pos += 1;
    }
    None
}

/// Faithful x86-64 gate matcher (scans the entire binary).
///
/// Unpatched: `\x80\x78\x08\x00\x74. \x48\x8b. \x24. \x48\x89. \x60`
/// Patched:   `\xc6\x40\x08\x01\x90\x90 ...`
fn match_x64(data: &[u8]) -> Option<(usize, bool)> {
    let patched = [0xc6, 0x40, 0x08, 0x01, 0x90, 0x90];
    if data.len() >= patched.len() {
        for i in 0..=(data.len() - patched.len()) {
            if data[i..i + patched.len()] == patched {
                return Some((i, true));
            }
        }
    }
    // Unpatched 15-byte wildcard pattern.
    let pat: [Option<u8>; 15] = [
        Some(0x80), Some(0x78), Some(0x08), Some(0x00), Some(0x74), None, Some(0x48),
        Some(0x8b), None, Some(0x24), None, Some(0x48), Some(0x89), None, Some(0x60),
    ];
    if let Some(off) = find_wildcard(data, &pat) {
        return Some((off, false));
    }
    None
}

/// Find a wildcard pattern (`None` = any byte) in `hay`; return first offset.
fn find_wildcard(hay: &[u8], pat: &[Option<u8>]) -> Option<usize> {
    if pat.is_empty() || hay.len() < pat.len() {
        return None;
    }
    'outer: for i in 0..=(hay.len() - pat.len()) {
        for (j, &p) in pat.iter().enumerate() {
            if let Some(b) = p {
                if hay[i + j] != b {
                    continue 'outer;
                }
            }
        }
        return Some(i);
    }
    None
}

enum Arch {
    Arm64,
    X64,
}

fn detect_arch(data: &[u8]) -> Option<Arch> {
    if match_arm64(data).is_some() {
        return Some(Arch::Arm64);
    }
    if match_x64(data).is_some() {
        return Some(Arch::X64);
    }
    None
}

// ---------------------------------------------------------------------------
// Logging.
// ---------------------------------------------------------------------------

fn log_path() -> PathBuf {
    if let Ok(p) = std::env::var("AG_WATCH_LOG") {
        if !p.is_empty() {
            return PathBuf::from(p);
        }
    }
    std::env::var("HOME")
        .map(|h| PathBuf::from(h).join("Library/Logs/ag-watch.log"))
        .unwrap_or_else(|_| PathBuf::from("/tmp/ag-watch.log"))
}

fn log_line(msg: &str) {
    let line = format!("[{}] {}\n", now_hms(), msg);
    print!("{}", line);
    let _ = std::io::stdout().flush();
    if let Ok(mut f) = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(log_path())
    {
        let _ = f.write_all(line.as_bytes());
    }
}

fn now_hms() -> String {
    let secs = SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    // Local-time is approximated via the TZ offset lookup (not perfect, but
    // adequate for a concise log line).
    let offset = local_tz_offset();
    let local = (secs as i64 + offset as i64) as u64;
    let (h, m, s) = (local / 3600 % 24, local / 60 % 60, local % 60);
    format!("{:02}:{:02}:{:02}", h, m, s)
}

fn local_tz_offset() -> i32 {
    // Use libc's localtime_r to get tm_gmtoff (seconds east of UTC).
    unsafe {
        let now = libc::time(std::ptr::null_mut());
        let mut tm: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&now, &mut tm).is_null() {
            return 0;
        }
        tm.tm_gmtoff as i32
    }
}

// ---------------------------------------------------------------------------
// Locate the language_server binary.
// ---------------------------------------------------------------------------

fn try_resolve(app_or_path: &str) -> Option<PathBuf> {
    let p = Path::new(app_or_path);
    if p.is_file() {
        return Some(p.to_path_buf());
    }
    if p.is_dir() {
        for sub in [
            "Contents/Resources/bin/language_server",
            "Contents/resources/bin/language_server",
            "resources/bin/language_server",
        ] {
            let c = p.join(sub);
            if c.is_file() {
                return Some(c);
            }
        }
    }
    None
}

fn auto_locate() -> Option<PathBuf> {
    for app in [
        "/Applications/Antigravity.app",
        "/Applications/Antigravity IDE.app",
    ] {
        if let Some(b) = try_resolve(app) {
            return Some(b);
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        for app in [
            "Applications/Antigravity.app",
            "Applications/Antigravity IDE.app",
        ] {
            let full = PathBuf::from(&home).join(app);
            if let Some(b) = try_resolve(full.to_str().unwrap_or("")) {
                return Some(b);
            }
        }
    }
    None
}

// ---------------------------------------------------------------------------
// Core: check status + apply patch.
// ---------------------------------------------------------------------------

fn apply_patch_in_place(binary: &Path) -> Result<(), String> {
    // Memory-map the (large ~200MB) binary instead of reading it fully into RAM:
    // lower resident memory and faster cold scan; only the touched pages are
    // faulted in and they are evicted afterwards.
    let file = fs::File::open(binary).map_err(|e| format!("open failed: {e}"))?;
    let len = file.metadata().map_err(|e| format!("stat failed: {e}"))?.len();
    if len < 16 {
        return Err(format!("file too short ({len} bytes) — transient update state"));
    }
    let mapping = unsafe {
        let ptr = libc::mmap(
            std::ptr::null_mut(),
            len as usize,
            libc::PROT_READ,
            libc::MAP_PRIVATE,
            file_fd(&file),
            0,
        );
        if ptr == libc::MAP_FAILED {
            return Err("mmap failed".into());
        }
        Mmap {
            ptr: ptr as *const u8,
            len: len as usize,
        }
    };
    let data: &[u8] = unsafe { std::slice::from_raw_parts(mapping.ptr, mapping.len) };

    let arch = detect_arch(data).ok_or("no known signature (unsupported version?)")?;

    let (off, patched) = match arch {
        Arch::Arm64 => match_arm64(data).ok_or("arm64 gate not found")?,
        Arch::X64 => match_x64(data).ok_or("x64 gate not found")?,
    };

    if patched {
        log_line(&format!(
            "already patched, nothing to do: {}",
            binary.display()
        ));
        return Ok(());
    }

    let fix: Vec<u8> = match arch {
        Arch::Arm64 => arm64_fix(),
        Arch::X64 => x64_fix(),
    };

    let mut out = data.to_vec();
    if off + fix.len() > out.len() {
        return Err("patch offset out of bounds".into());
    }
    out[off..off + fix.len()].copy_from_slice(&fix);

    // Backup original (idempotent).
    let bak = {
        let mut s = binary.as_os_str().to_os_string();
        s.push(".agybak");
        PathBuf::from(s)
    };
    if !bak.exists() {
        fs::copy(binary, &bak).map_err(|e| format!("backup failed: {e}"))?;
        log_line(&format!("backup created: {}", bak.display()));
    }

    // Atomic write via temp file + rename (preserve mode).
    let dir = binary.parent().unwrap_or(Path::new("/"));
    let tmp = dir.join(format!(".ag-watch.{}.tmp", std::process::id()));
    fs::write(&tmp, &out).map_err(|e| format!("write tmp failed: {e}"))?;
    if let Ok(meta) = fs::metadata(binary) {
        let mode = meta.mode();
        let _ = fs::set_permissions(&tmp, fs::Permissions::from_mode(mode));
    }
    if let Err(e) = fs::rename(&tmp, binary) {
        let _ = fs::remove_file(&tmp);
        return Err(format!("rename failed: {e}"));
    }

    log_line(&format!(
        "PATCHED OK arch={} off=0x{:x}",
        arch_name(&arch),
        off
    ));

    // Re-sign on macOS.
    if cfg!(target_os = "macos") {
        resign_macos(binary);
    }

    Ok(())
}

/// Helper to extract a raw fd from a `File` for mmap.
fn file_fd(f: &fs::File) -> i32 {
    use std::os::unix::io::AsRawFd;
    f.as_raw_fd()
}

struct Mmap {
    ptr: *const u8,
    len: usize,
}

impl Drop for Mmap {
    fn drop(&mut self) {
        unsafe { libc::munmap(self.ptr as *mut libc::c_void, self.len) };
    }
}

fn arch_name(a: &Arch) -> &'static str {
    match a {
        Arch::Arm64 => "arm64",
        Arch::X64 => "x86-64",
    }
}

fn resign_macos(binary: &Path) {
    let r = Command::new("/usr/bin/codesign")
        .args(["--force", "--sign", "-"])
        .arg(binary)
        .output();
    match r {
        Ok(o) if o.status.success() => log_line("re-signed binary (ad-hoc)"),
        _ => log_line("warning: codesign failed"),
    }
    if let Some(app) = find_app_bundle(binary) {
        let r = Command::new("/usr/bin/codesign")
            .args(["--force", "--deep", "--sign", "-"])
            .arg(&app)
            .output();
        match r {
            Ok(o) if o.status.success() => log_line("re-signed .app bundle (ad-hoc)"),
            _ => log_line("warning: .app re-sign failed"),
        }
    }
}

fn find_app_bundle(p: &Path) -> Option<PathBuf> {
    let mut cur = p.to_path_buf();
    while let Some(parent) = cur.parent() {
        if cur.extension().map(|e| e == "app").unwrap_or(false) {
            return Some(cur.clone());
        }
        if parent == cur {
            break;
        }
        cur = parent.to_path_buf();
    }
    None
}

// ---------------------------------------------------------------------------
// kqueue-based event watcher (energy efficient: sleeps in kernel, no polling).
// ---------------------------------------------------------------------------

struct Watcher {
    kq: i32,
    fd: i32,
    watched: PathBuf,
}

impl Watcher {
    fn new(path: &Path) -> Result<Self, String> {
        let kq = unsafe { libc::kqueue() };
        if kq < 0 {
            return Err("kqueue() failed".into());
        }
        let cpath = CString::new(path.to_str().unwrap_or(""))
            .map_err(|_| "invalid path".to_string())?;
        let fd = unsafe { libc::open(cpath.as_ptr(), libc::O_RDONLY) };
        if fd < 0 {
            unsafe { libc::close(kq) };
            return Err("open() failed".into());
        }
        let w = Watcher {
            kq,
            fd,
            watched: path.to_path_buf(),
        };
        w.register(w.fd)?;
        Ok(w)
    }

    fn register(&self, fd: i32) -> Result<(), String> {
        let mut kev = libc::kevent {
            ident: fd as libc::uintptr_t,
            filter: libc::EVFILT_VNODE,
            flags: libc::EV_ADD | libc::EV_CLEAR,
            fflags: libc::NOTE_WRITE | libc::NOTE_RENAME | libc::NOTE_DELETE | libc::NOTE_ATTRIB,
            data: 0,
            udata: std::ptr::null_mut(),
        };
        let r = unsafe {
            libc::kevent(self.kq, &mut kev, 1, std::ptr::null_mut(), 0, std::ptr::null())
        };
        if r < 0 {
            return Err("kevent register failed".into());
        }
        Ok(())
    }

    /// Block until the watched file changes. Re-opens and re-registers on the
    /// (possibly new) inode afterwards so a subsequent rename/replace is still
    /// caught — electron-updater replaces the file, changing its inode.
    fn wait_and_refresh(&mut self) -> Result<(), String> {
        let mut events: [libc::kevent; 1] = [libc::kevent {
            ident: 0,
            filter: 0,
            flags: 0,
            fflags: 0,
            data: 0,
            udata: std::ptr::null_mut(),
        }];
        loop {
            let n = unsafe {
                libc::kevent(self.kq, std::ptr::null(), 0, events.as_mut_ptr(), 1, std::ptr::null())
            };
            if n < 0 {
                let e = std::io::Error::last_os_error();
                if e.kind() == std::io::ErrorKind::Interrupted {
                    continue;
                }
                return Err(format!("kevent wait failed: {e}"));
            }
            if n > 0 {
                let cpath = CString::new(self.watched.to_str().unwrap_or(""))
                    .map_err(|_| "invalid path".to_string())?;
                let new_fd = unsafe { libc::open(cpath.as_ptr(), libc::O_RDONLY) };
                if new_fd >= 0 {
                    unsafe { libc::close(self.fd) };
                    self.fd = new_fd;
                    let _ = self.register(self.fd);
                }
                return Ok(());
            }
        }
    }
}

impl Drop for Watcher {
    fn drop(&mut self) {
        unsafe {
            libc::close(self.fd);
            libc::close(self.kq);
        }
    }
}

// ---------------------------------------------------------------------------
// main
// ---------------------------------------------------------------------------

/// Restore the original binary from the `.agybak` backup.
fn revert_patch(binary: &Path) -> Result<(), String> {
    let bak = {
        let mut s = binary.as_os_str().to_os_string();
        s.push(".agybak");
        PathBuf::from(s)
    };
    if !bak.exists() {
        return Err("no backup (.agybak) found — nothing to revert".into());
    }
    let data = fs::read(binary).map_err(|e| format!("read failed: {e}"))?;
    let arch = detect_arch(&data).ok_or("can't determine arch (already reverted?)")?;
    let (_, patched) = match arch {
        Arch::Arm64 => match_arm64(&data).ok_or("arm64 gate not found")?,
        Arch::X64 => match_x64(&data).ok_or("x64 gate not found")?,
    };
    if !patched {
        log_line("not patched — nothing to revert");
        return Ok(());
    }
    let bak_data = fs::read(&bak).map_err(|e| format!("read backup failed: {e}"))?;
    fs::write(binary, &bak_data).map_err(|e| format!("revert write failed: {e}"))?;
    log_line("REVERTED original restored from backup");
    if cfg!(target_os = "macos") {
        resign_macos(binary);
    }
    Ok(())
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let explicit = args.get(1).cloned();
    let mode = args.get(2).cloned().unwrap_or_default();

    let binary = match &explicit {
        Some(a) => try_resolve(a).or_else(auto_locate),
        None => auto_locate(),
    };

    let Some(binary) = binary else {
        log_line("language_server not found; nothing to do");
        std::process::exit(1);
    };

    match mode.as_str() {
        "revert" => {
            if let Err(e) = revert_patch(&binary) {
                log_line(&format!("revert: {e}"));
                std::process::exit(1);
            }
            return;
        }
        "status" => {
            let data = fs::read(&binary).unwrap_or_default();
            if data.len() < 16 {
                log_line("status: UNKNOWN (too short)");
                return;
            }
            match detect_arch(&data) {
                None => log_line("status: UNKNOWN (no signature)"),
                Some(arch) => {
                    let patched = match arch {
                        Arch::Arm64 => match_arm64(&data).map(|(_, p)| p),
                        Arch::X64 => match_x64(&data).map(|(_, p)| p),
                    };
                    log_line(&format!(
                        "status: {} ({})",
                        if patched.unwrap_or(false) { "PATCHED" } else { "UNPATCHED" },
                        arch_name(&arch)
                    ));
                }
            }
            return;
        }
        "apply" | "once" => {
            if let Err(e) = apply_patch_in_place(&binary) {
                log_line(&format!("apply: {e}"));
                std::process::exit(1);
            }
            return;
        }
        _ => {
            // daemon mode: patch once, then block in kqueue.
        }
    }

    // Initial check (idempotent no-op if already patched).
    if let Err(e) = apply_patch_in_place(&binary) {
        log_line(&format!("initial check: {e}"));
    }

    let mut watcher = match Watcher::new(&binary) {
        Ok(w) => w,
        Err(e) => {
            log_line(&format!("watcher init failed ({e}) — exiting"));
            return;
        }
    };

    log_line(&format!(
        "watching {} (kqueue, event-driven, no polling)",
        binary.display()
    ));

    loop {
        if let Err(e) = watcher.wait_and_refresh() {
            log_line(&format!("wait error: {e}"));
            std::thread::sleep(std::time::Duration::from_secs(5));
        }
        // Retry a few times: during an update the file may be transiently short
        // (truncated before the new content lands).
        for attempt in 0..5 {
            match apply_patch_in_place(&binary) {
                Ok(()) => break,
                Err(e) => {
                    if attempt == 4 {
                        log_line(&format!("re-check after event: {e}"));
                    } else {
                        std::thread::sleep(std::time::Duration::from_millis(400));
                    }
                }
            }
        }
    }
}
