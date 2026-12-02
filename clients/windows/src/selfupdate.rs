//! Installing a newer version when Update to vX.Y.Z is chosen in the tray's menu (never on its own). The release's program is
//! downloaded from GitHub into memory, and is used only when the release's signature over its checksum record
//! ("<sha256>  headroom-desktop-<version>-windows-x64.exe") verifies with the public key built in here: a file changed on the way,
//! or another version's, is refused. Then it takes this program's place: it is written beside it in a file only this app can
//! open, this one is renamed aside (Windows lets a running program be renamed, not overwritten), the new one is renamed to its name
//! through the handle it was written with, and the app starts again from it. What was renamed aside is deleted a day later. The
//! app doesn't end in the middle of that switch (a Quit waits for it). The download carries nothing about the user, their server or their token, and the addresses are
//! built here from the checked version, never taken from an answer.

use std::path::{Path, PathBuf};
use std::time::Duration;
use windows::Win32::Security::Cryptography::{
    BCryptDestroyKey, BCryptHash, BCryptImportKeyPair, BCryptVerifySignature,
    BCRYPT_ECCPUBLIC_BLOB, BCRYPT_ECDSA_P256_ALG_HANDLE, BCRYPT_ECDSA_PUBLIC_P256_MAGIC,
    BCRYPT_FLAGS, BCRYPT_KEY_HANDLE, BCRYPT_SHA256_ALG_HANDLE,
};

const DOWNLOAD: &str = "https://github.com/n3dypop/headroom/releases/download/";
/** The program is a few megabytes */
const MAX_EXE_BYTES: u64 = 64 * 1024 * 1024;
/** A signature is about 72 bytes */
const MAX_SIG_BYTES: u64 = 1024;
/** The release signing key's public half (P-256: X, then Y), as in release-signing.pub.pem at the repository's root */
const PUBLIC_KEY: [u8; 64] = [
    0x58, 0x46, 0x7c, 0xca, 0xb7, 0x51, 0xf7, 0x11, 0x3c, 0xfb, 0xaf, 0xfb, 0xe8, 0x2f, 0x8e, 0x4d,
    0x53, 0x66, 0x72, 0x71, 0xc3, 0x3d, 0xdb, 0x21, 0x98, 0xb7, 0x15, 0x68, 0x95, 0x7b, 0xdb, 0xc3,
    0x26, 0xd7, 0x49, 0x9f, 0x14, 0x06, 0x2b, 0xd6, 0x5b, 0x55, 0x27, 0x57, 0xd5, 0x95, 0xb3, 0xaf,
    0x83, 0xb3, 0xcc, 0xca, 0x5b, 0x5b, 0x58, 0x3b, 0xa4, 0x97, 0x14, 0xa9, 0xec, 0x07, 0x20, 0x85,
];
/** The app's exit code asking the watcher (started at sign-in) to start it again at once, from the program now in its place */
pub const RESTART_CODE: i32 = 75;
/** Set for the copy started from the new program by one started by hand: the process id of the copy to wait for */
pub const AFTER: &str = "HEADROOM_DESKTOP_AFTER";
/** A copy renamed aside is kept this long (to go back by hand) */
const KEEP_ASIDE_MS: u64 = 24 * 3_600_000;
/** Access for the new program's file while it is written and renamed: write, its access list (WRITE_DAC; READ_CONTROL comes with
 * the write), and delete (for the rename) */
const WRITE_AND_DELETE: u32 = 0x0012_0116 | 0x0004_0000 | 0x0001_0000;

/** The release's program for a version tag vX.Y.Z (None for any other tag) */
pub fn asset_name(tag: &str) -> Option<String> {
    let (a, b, c) = crate::update::parse_tag(tag)?;
    Some(format!("headroom-desktop-{a}.{b}.{c}-windows-x64.exe"))
}

/** The checksum record the release signs: the SHA-256 in lowercase hex, two spaces, and the file's name */
pub fn record(digest: &[u8; 32], name: &str) -> String {
    let hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();
    format!("{hex}  {name}")
}

/** SHA-256, from Windows' own cryptography */
pub fn sha256(data: &[u8]) -> Option<[u8; 32]> {
    let mut out = [0u8; 32];
    unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, data, &mut out) }
        .is_ok()
        .then_some(out)
}

/** An ECDSA signature in DER (SEQUENCE of the INTEGERs r and s, as OpenSSL writes it) as r then s, 32 bytes each. Anything
 * else, or anything after it, is refused */
pub fn der_to_raw(der: &[u8]) -> Option<[u8; 64]> {
    let (&tag, rest) = der.split_first()?;
    let (&len, body) = rest.split_first()?;
    if tag != 0x30 || len >= 0x80 || body.len() != len as usize {
        return None;
    }
    let mut out = [0u8; 64];
    let mut at = body;
    for half in out.chunks_mut(32) {
        let (&t, rest) = at.split_first()?;
        let (&n, rest) = rest.split_first()?;
        let n = n as usize;
        if t != 0x02 || n == 0 || n > 33 || rest.len() < n {
            return None;
        }
        let (int, next) = rest.split_at(n);
        // Positive and in its shortest form: a leading zero only before a byte with the top bit set
        if int[0] & 0x80 != 0 || (n > 1 && int[0] == 0 && int[1] & 0x80 == 0) {
            return None;
        }
        let int = if n == 33 {
            if int[0] != 0 {
                return None;
            }
            &int[1..]
        } else {
            int
        };
        half[32 - int.len()..].copy_from_slice(int);
        at = next;
    }
    at.is_empty().then_some(out)
}

/** Whether `der` is the signature of `message` by the P-256 key `key` (X, then Y), with SHA-256 */
pub fn verify(key: &[u8; 64], message: &[u8], der: &[u8]) -> bool {
    let (Some(sig), Some(hash)) = (der_to_raw(der), sha256(message)) else {
        return false;
    };
    let mut blob = Vec::with_capacity(72);
    blob.extend(BCRYPT_ECDSA_PUBLIC_P256_MAGIC.to_le_bytes());
    blob.extend(32u32.to_le_bytes());
    blob.extend(key);
    unsafe {
        let mut handle = BCRYPT_KEY_HANDLE::default();
        if BCryptImportKeyPair(
            BCRYPT_ECDSA_P256_ALG_HANDLE,
            None,
            BCRYPT_ECCPUBLIC_BLOB,
            &mut handle,
            &blob,
            0,
        )
        .is_err()
        {
            return false;
        }
        let ok = BCryptVerifySignature(handle, None, &hash, &sig, BCRYPT_FLAGS(0)).is_ok();
        let _ = BCryptDestroyKey(handle);
        ok
    }
}

/** Whether a download is the release's program `name`: its signed record verifies with `key`, and it is an x64 program */
pub fn genuine(key: &[u8; 64], name: &str, exe: &[u8], sig: &[u8]) -> bool {
    let Some(digest) = sha256(exe) else {
        return false;
    };
    verify(key, record(&digest, name).as_bytes(), sig) && is_x64_program(exe)
}

/** A Windows program for x64 (PE, machine 0x8664) */
fn is_x64_program(exe: &[u8]) -> bool {
    let at = |i: usize, n: usize| exe.get(i..i + n);
    let Some(pe) = at(0x3c, 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize)
    else {
        return false;
    };
    exe.starts_with(b"MZ")
        && at(pe, 4) == Some(b"PE\0\0".as_slice())
        && at(pe + 4, 2) == Some([0x64, 0x86].as_slice())
}

/** Why an update couldn't be installed, said in the notification */
#[derive(Debug, PartialEq)]
pub enum Failed {
    Download,
    Signature,
    Folder,
    /** The program on disk isn't the one this app started from (another copy, as in another Windows session, replaced it) */
    Changed,
    /** The app is ending */
    Ending,
}

impl Failed {
    pub fn says(&self) -> &'static str {
        match self {
            Failed::Download => "It couldn't be downloaded.",
            Failed::Signature => {
                "The download didn't carry the release's signature, so it wasn't used."
            }
            Failed::Folder => "The folder Headroom runs from can't be written to.",
            Failed::Changed => "Headroom's program was replaced since it started. Start Headroom again, then update.",
            Failed::Ending => "Headroom was ending.",
        }
    }
}

/** One GET from GitHub's release downloads (which send it on to their file host), at most `max` bytes */
fn download(url: &str, max: u64) -> Option<Vec<u8>> {
    use ureq::tls::{RootCerts, TlsConfig, TlsProvider};
    let tls = TlsConfig::builder()
        .provider(TlsProvider::NativeTls)
        .root_certs(RootCerts::PlatformVerifier)
        .build();
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .tls_config(tls)
        .https_only(true)
        .max_redirects(5)
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(300)))
        .build()
        .into();
    let response = agent
        .get(url)
        .header("User-Agent", "headroom-desktop")
        .call()
        .ok()?;
    if response.status().as_u16() != 200 {
        return None;
    }
    response
        .into_body()
        .with_config()
        .limit(max)
        .read_to_vec()
        .ok()
}

/** A name beside `exe` for this program renamed aside: `<name>.<ms>.old` */
fn aside(exe: &Path, ms: u64) -> Option<PathBuf> {
    let name = exe.file_name()?.to_str()?;
    Some(exe.with_file_name(format!("{name}.{ms}.old")))
}

/** When `file` was renamed aside, if it is one of `exe`'s copies renamed aside */
fn aside_at(exe_name: &str, file: &str) -> Option<u64> {
    let ms = file
        .strip_prefix(exe_name)?
        .strip_prefix('.')?
        .strip_suffix(".old")?;
    (!ms.is_empty() && ms.bytes().all(|b| b.is_ascii_digit()))
        .then(|| ms.parse().ok())
        .flatten()
}

/** What the program on disk was when the app started (its size, creation and last write times), to tell if it was replaced */
static OWN: std::sync::OnceLock<Option<(u64, u64, u64)>> = std::sync::OnceLock::new();

fn identity(exe: &Path) -> Option<(u64, u64, u64)> {
    use std::os::windows::fs::MetadataExt;
    let m = std::fs::metadata(exe).ok()?;
    Some((m.len(), m.creation_time(), m.last_write_time()))
}

/** At the start: what the program on disk is */
pub fn remember_own() {
    let _ = OWN.set(std::env::current_exe().ok().and_then(|p| identity(&p)));
}

/** The switch of programs, and whether the app is ending (then no switch starts) */
static SWITCH: std::sync::Mutex<bool> = std::sync::Mutex::new(false);

/** The app is ending: waits for a switch under way, and starts none after. Held until the process ends */
pub fn no_more_switches() -> std::sync::MutexGuard<'static, bool> {
    let mut ending = SWITCH.lock().unwrap_or_else(|e| e.into_inner());
    *ending = true;
    ending
}

/** `path` (a full path, as current_exe gives) for Windows' own calls, ending in a 0: past what a plain path allows (as std
 * does, from 248 characters), in the \\?\ form, so a program in a deep folder can still be updated */
fn long_path(path: &Path) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    let raw: Vec<u16> = path.as_os_str().encode_wide().collect();
    let starts = |p: &str| raw.starts_with(&p.encode_utf16().collect::<Vec<_>>());
    let mut out: Vec<u16> = Vec::with_capacity(raw.len() + 9);
    if raw.len() < 248 || starts(r"\\?\") {
        out.extend(&raw);
    } else if starts(r"\\") {
        out.extend(r"\\?\UNC\".encode_utf16());
        out.extend(&raw[2..]);
    } else {
        out.extend(r"\\?\".encode_utf16());
        out.extend(&raw);
    }
    out.push(0);
    out
}

/** Creates the new program's file: new (one already there, maybe put by someone else, is refused), open to no one else while it
 * is written, and from the start open only to its owner (this user), until it is given the program's access list */
fn create_staged(path: &Path) -> Option<std::fs::File> {
    use std::os::windows::io::FromRawHandle;
    use windows::core::{w, PCWSTR};
    use windows::Win32::Foundation::{LocalFree, HLOCAL};
    use windows::Win32::Security::Authorization::{
        ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
    };
    use windows::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
    use windows::Win32::Storage::FileSystem::{
        CreateFileW, CREATE_NEW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_MODE,
    };
    let wide = long_path(path);
    unsafe {
        let mut sd = PSECURITY_DESCRIPTOR::default();
        // The owner only, not inherited from the folder
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            w!("D:P(A;;FA;;;OW)"),
            SDDL_REVISION_1,
            &mut sd,
            None,
        )
        .ok()?;
        let sa = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: sd.0,
            bInheritHandle: false.into(),
        };
        let h = CreateFileW(
            PCWSTR(wide.as_ptr()),
            WRITE_AND_DELETE,
            FILE_SHARE_MODE(0),
            Some(&sa),
            CREATE_NEW,
            FILE_ATTRIBUTE_NORMAL,
            None,
        );
        let _ = LocalFree(Some(HLOCAL(sd.0)));
        Some(std::fs::File::from_raw_handle(h.ok()?.0))
    }
}

/** Gives the open file `f` the access list `from` has, kept the same way: its own entries, and the folder's inherited when
 * `from` inherits them (so a change to the folder's reaches it as it did the program before), else none. A drive without access
 * lists (FAT, exFAT) has nothing to keep */
fn match_access(from: &Path, f: &std::fs::File) -> bool {
    use std::os::windows::io::AsRawHandle;
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{LocalFree, HANDLE, HLOCAL};
    use windows::Win32::Security::Authorization::{
        GetNamedSecurityInfoW, SetSecurityInfo, SE_FILE_OBJECT,
    };
    use windows::Win32::Security::{
        GetSecurityDescriptorControl, ACL, DACL_SECURITY_INFORMATION,
        PROTECTED_DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, SE_DACL_PROTECTED,
        UNPROTECTED_DACL_SECURITY_INFORMATION,
    };
    use windows::Win32::Storage::FileSystem::GetVolumeInformationByHandleW;
    /** FILE_PERSISTENT_ACLS: the drive keeps access lists */
    const PERSISTENT_ACLS: u32 = 0x8;
    let handle = HANDLE(f.as_raw_handle());
    let wide = long_path(from);
    unsafe {
        let mut flags = 0u32;
        if GetVolumeInformationByHandleW(handle, None, None, None, Some(&mut flags), None).is_err()
        {
            return false;
        }
        if flags & PERSISTENT_ACLS == 0 {
            return true;
        }
        let mut dacl: *mut ACL = std::ptr::null_mut();
        let mut sd = PSECURITY_DESCRIPTOR::default();
        if GetNamedSecurityInfoW(
            PCWSTR(wide.as_ptr()),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION,
            None,
            None,
            Some(&mut dacl),
            None,
            &mut sd,
        )
        .is_err()
        {
            return false;
        }
        let (mut control, mut revision) = (0u16, 0u32);
        let ok = GetSecurityDescriptorControl(sd, &mut control, &mut revision).is_ok() && {
            let how = if control & SE_DACL_PROTECTED.0 != 0 {
                PROTECTED_DACL_SECURITY_INFORMATION
            } else {
                UNPROTECTED_DACL_SECURITY_INFORMATION
            };
            SetSecurityInfo(
                handle,
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION | how,
                None,
                None,
                Some(dacl),
                None,
            )
            .is_ok()
        };
        let _ = LocalFree(Some(HLOCAL(sd.0)));
        ok
    }
}

/** Renames the open file `f` to `to` (a full path), so the file renamed is the one written */
fn rename_handle(f: &std::fs::File, to: &Path) -> bool {
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::Storage::FileSystem::{
        FileRenameInfo, SetFileInformationByHandle, FILE_RENAME_INFO,
    };
    let mut name = long_path(to);
    name.pop();
    let at = std::mem::offset_of!(FILE_RENAME_INFO, FileName);
    let size = at + (name.len() + 1) * 2;
    // u64s, for the struct's alignment
    let mut buf = vec![0u64; size.div_ceil(8)];
    unsafe {
        let info = buf.as_mut_ptr() as *mut FILE_RENAME_INFO;
        (*info).FileNameLength = (name.len() * 2) as u32;
        let dst = (buf.as_mut_ptr() as *mut u8).add(at) as *mut u16;
        std::ptr::copy_nonoverlapping(name.as_ptr(), dst, name.len());
        SetFileInformationByHandle(
            HANDLE(f.as_raw_handle()),
            FileRenameInfo,
            buf.as_ptr() as *const _,
            size as u32,
        )
        .is_ok()
    }
}

/** Puts `new` in `exe`'s place: written beside it in a new file only this app can open (one already there, maybe put by
 * someone else, is refused), `exe` renamed aside, then the new one renamed to its name through its handle (put back on a
 * failure) */
fn replace(exe: &Path, new: &[u8], ms: u64, own: Option<(u64, u64, u64)>) -> Result<(), Failed> {
    use std::io::Write;
    let name = exe
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or(Failed::Folder)?;
    let staged = exe.with_file_name(format!("{name}.new"));
    let old = aside(exe, ms).ok_or(Failed::Folder)?;
    let Some(mut f) = create_staged(&staged) else {
        return Err(Failed::Folder);
    };
    // Checked once this app holds the new file: a copy in another Windows session that switched first is seen here, and one
    // switching later waits for the file
    if own.is_none() || identity(exe) != own {
        drop(f);
        let _ = std::fs::remove_file(&staged);
        return Err(Failed::Changed);
    }
    let written = f.write_all(new).and_then(|_| f.sync_all());
    let switched = written.is_ok() && match_access(exe, &f) && {
        if std::fs::rename(exe, &old).is_err() {
            false
        } else if rename_handle(&f, exe) {
            true
        } else {
            let _ = std::fs::rename(&old, exe);
            false
        }
    };
    drop(f);
    if !switched {
        let _ = std::fs::remove_file(&staged);
        return Err(Failed::Folder);
    }
    Ok(())
}

/** Downloads version `tag`, checks it, and puts it in this program's place (run off the window's thread) */
pub fn install(tag: &str) -> Result<(), Failed> {
    let name = asset_name(tag).ok_or(Failed::Download)?;
    let exe =
        download(&format!("{DOWNLOAD}{tag}/{name}"), MAX_EXE_BYTES).ok_or(Failed::Download)?;
    let sig = download(&format!("{DOWNLOAD}{tag}/{name}.sha256.sig"), MAX_SIG_BYTES)
        .ok_or(Failed::Download)?;
    if !genuine(&PUBLIC_KEY, &name, &exe, &sig) {
        return Err(Failed::Signature);
    }
    let path = std::env::current_exe().map_err(|_| Failed::Folder)?;
    let switch = SWITCH.lock().unwrap_or_else(|e| e.into_inner());
    if *switch {
        return Err(Failed::Ending);
    }
    // Replaced since the start (another copy updated it): not switched back to this version
    replace(
        &path,
        &exe,
        crate::now_ms() as u64,
        OWN.get().copied().flatten(),
    )
}

/** At the start: this program's copies renamed aside by an update a day ago or more, and one left half written, are deleted (one
 * still running, as the watcher started at sign-in before the update, stays until a later start) */
pub fn clean_up() {
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let (Some(dir), Some(name)) = (exe.parent(), exe.file_name().and_then(|n| n.to_str())) else {
        return;
    };
    // One left half written (the app ended while it was being written)
    let _ = std::fs::remove_file(exe.with_file_name(format!("{name}.new")));
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let now = crate::now_ms() as u64;
    for e in entries.flatten() {
        let at = e.file_name().to_str().and_then(|f| aside_at(name, f));
        if at.is_some_and(|at| now.saturating_sub(at) >= KEEP_ASIDE_MS || at > now) {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/** Started from the new program by a copy started by hand: waits (at most 15 s) for that copy to end, so this one can take the
 * one-per-sign-in lock */
pub fn wait_for_the_copy_before() {
    let Some(pid) = std::env::var(AFTER)
        .ok()
        .and_then(|p| p.parse::<u32>().ok())
    else {
        return;
    };
    // Not passed on to what this copy starts
    std::env::remove_var(AFTER);
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{
        OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE,
    };
    unsafe {
        if let Ok(h) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) {
            let _ = WaitForSingleObject(h, 15_000);
            let _ = CloseHandle(h);
        }
    }
}

/** Starts the new program (now under this one's name) for a copy started by hand, under a watcher of its own (which starts it
 * again if it ends abnormally); the app waits for this one to end */
pub fn start_new() -> bool {
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    std::process::Command::new(exe)
        .arg(crate::keep::FLAG)
        .env(AFTER, std::process::id().to_string())
        .spawn()
        .is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(s: &str) -> Vec<u8> {
        (0..s.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
            .collect()
    }

    /** A key made for these tests only (its private half was thrown away), and a signature OpenSSL made with it
     * (`openssl dgst -sha256 -sign`) over the record of the bytes "test exe" named as version 9.9.9's program */
    fn fixture() -> ([u8; 64], Vec<u8>, String) {
        let key: [u8; 64] = hex("96838cceec0685c1d71662080707c3b7afa89eaee8c3baeadffecc43e0bb430c7f6da345f289cba2c2d0cbf6d2f459e25ac3578d894d0fc74280b312a6a1ce08")
            .try_into()
            .unwrap();
        let sig = hex("3046022100ac5110323c68f6298178385fa071a60887be07a85a38cf392a94c7be87ebbe23022100cd1c94028d9e615de6dd4ed5549a2554ac8309108b2e723d5618b8797aef1010");
        (key, sig, asset_name("v9.9.9").unwrap())
    }

    /** The key built in is the one in release-signing.pub.pem, which the Release workflow checks every signature with */
    #[test]
    fn the_key_built_in_is_the_releases() {
        let pem = include_str!("../../../release-signing.pub.pem");
        let b64: String = pem.lines().filter(|l| !l.starts_with("-----")).collect();
        let value = |c: u8| match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => panic!("not base64"),
        };
        let mut der = Vec::new();
        let (mut acc, mut bits) = (0u32, 0);
        for c in b64.bytes().filter(|&c| c != b'=') {
            acc = (acc << 6) | value(c) as u32;
            bits += 6;
            if bits >= 8 {
                bits -= 8;
                der.push((acc >> bits) as u8);
            }
        }
        // SubjectPublicKeyInfo of an uncompressed P-256 key: the algorithm (EC, prime256v1), then 04, X and Y
        let head = hex("3059301306072a8648ce3d020106082a8648ce3d03010703420004");
        assert_eq!(der.len(), head.len() + 64);
        assert_eq!(&der[..head.len()], &head[..]);
        assert_eq!(&der[head.len()..], &PUBLIC_KEY[..]);
    }

    #[test]
    fn the_programs_name_is_built_from_the_version_only() {
        assert_eq!(
            asset_name("v0.3.2").as_deref(),
            Some("headroom-desktop-0.3.2-windows-x64.exe")
        );
        for bad in ["0.3.2", "v0.3", "v0.3.2/../x", "v0.3.2-rc1", ""] {
            assert_eq!(asset_name(bad), None, "{bad}");
        }
    }

    #[test]
    fn sha256_is_windows_own() {
        let d = sha256(b"abc").unwrap();
        assert_eq!(
            record(&d, "f"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad  f"
        );
    }

    #[test]
    fn a_signature_by_openssl_verifies_only_for_its_record() {
        let (key, sig, name) = fixture();
        let digest = sha256(b"test exe").unwrap();
        let rec = record(&digest, &name);
        assert_eq!(
            rec,
            "2af5a3454debc7ecbe934ba0ac5ab116a15f6573e292b8e671938b63b08489fc  headroom-desktop-9.9.9-windows-x64.exe"
        );
        assert!(verify(&key, rec.as_bytes(), &sig));
        // Another file, another version's name, a final newline: refused
        let other = record(&sha256(b"test exf").unwrap(), &name);
        assert!(!verify(&key, other.as_bytes(), &sig));
        let older = record(&digest, &asset_name("v9.9.8").unwrap());
        assert!(!verify(&key, older.as_bytes(), &sig));
        assert!(!verify(&key, format!("{rec}\n").as_bytes(), &sig));
        // A changed signature, or bytes after it: refused
        let mut changed = sig.clone();
        changed[10] ^= 1;
        assert!(!verify(&key, rec.as_bytes(), &changed));
        let mut longer = sig.clone();
        longer.push(0);
        assert!(!verify(&key, rec.as_bytes(), &longer));
        // Another key: refused
        let mut other_key = key;
        other_key[63] ^= 1;
        assert!(!verify(&other_key, rec.as_bytes(), &sig));
        // The key built in is not the test key
        assert_ne!(PUBLIC_KEY, key);
    }

    #[test]
    fn a_download_must_also_be_an_x64_program() {
        let (key, sig, name) = fixture();
        // The signed bytes "test exe" are no program
        assert!(!genuine(&key, &name, b"test exe", &sig));
        let mut exe = vec![0u8; 0x100];
        exe[..2].copy_from_slice(b"MZ");
        exe[0x3c] = 0x80;
        exe[0x80..0x84].copy_from_slice(b"PE\0\0");
        exe[0x84..0x86].copy_from_slice(&[0x64, 0x86]);
        assert!(is_x64_program(&exe));
        exe[0x84] = 0x4c; // x86
        assert!(!is_x64_program(&exe));
        exe[0x3c] = 0xff;
        assert!(!is_x64_program(&exe), "past the end");
    }

    #[test]
    fn only_der_signatures_in_their_shortest_form_are_read() {
        let int = |b: &[u8]| [&[0x02, b.len() as u8][..], b].concat();
        let seq = |a: &[u8], b: &[u8]| {
            let body = [a, b].concat();
            [&[0x30, body.len() as u8][..], &body].concat()
        };
        let mut want = [0u8; 64];
        want[31] = 1;
        want[63] = 0x80;
        assert_eq!(der_to_raw(&seq(&int(&[1]), &int(&[0, 0x80]))), Some(want));
        let full = [0x7f; 32];
        assert!(der_to_raw(&seq(&int(&full), &int(&full))).is_some());
        for bad in [
            seq(&int(&[0, 1]), &int(&[1])),  // a needless leading zero
            seq(&int(&[0x80]), &int(&[1])),  // negative
            seq(&int(&[]), &int(&[1])),      // empty
            seq(&int(&[1; 33]), &int(&[1])), // too long
            seq(&int(&[1]), &[]),            // one integer
            [seq(&int(&[1]), &int(&[1])), vec![0]].concat(), // something after
        ] {
            assert_eq!(der_to_raw(&bad), None, "{bad:02x?}");
        }
    }

    #[test]
    fn copies_renamed_aside_are_told_apart() {
        let exe = Path::new(r"C:\x\headroom-desktop.exe");
        let old = aside(exe, 123).unwrap();
        assert_eq!(
            old.file_name().unwrap().to_str(),
            Some("headroom-desktop.exe.123.old")
        );
        assert_eq!(
            aside_at("headroom-desktop.exe", "headroom-desktop.exe.123.old"),
            Some(123)
        );
        for other in [
            "headroom-desktop.exe",
            "headroom-desktop.exe.new",
            "headroom-desktop.exe..old",
            "headroom-desktop.exe.12a.old",
            "other.exe.123.old",
        ] {
            assert_eq!(aside_at("headroom-desktop.exe", other), None, "{other}");
        }
    }

    fn dacl_protected(path: &Path) -> bool {
        use std::os::windows::ffi::OsStrExt;
        use windows::core::PCWSTR;
        use windows::Win32::Foundation::{LocalFree, HLOCAL};
        use windows::Win32::Security::Authorization::{GetNamedSecurityInfoW, SE_FILE_OBJECT};
        use windows::Win32::Security::{
            GetSecurityDescriptorControl, ACL, DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR,
            SE_DACL_PROTECTED,
        };
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
        unsafe {
            let mut dacl: *mut ACL = std::ptr::null_mut();
            let mut sd = PSECURITY_DESCRIPTOR::default();
            assert!(GetNamedSecurityInfoW(
                PCWSTR(wide.as_ptr()),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION,
                None,
                None,
                Some(&mut dacl),
                None,
                &mut sd,
            )
            .is_ok());
            let (mut control, mut revision) = (0u16, 0u32);
            GetSecurityDescriptorControl(sd, &mut control, &mut revision).unwrap();
            let _ = LocalFree(Some(HLOCAL(sd.0)));
            control & SE_DACL_PROTECTED.0 != 0
        }
    }

    #[test]
    fn a_long_path_takes_the_form_for_long_paths() {
        let text = |p: &str| String::from_utf16(&long_path(Path::new(p))).unwrap();
        assert_eq!(text(r"C:\x\a.exe"), "C:\\x\\a.exe\0");
        let deep = format!(r"C:\{}\a.exe", "d".repeat(250));
        assert_eq!(text(&deep), format!(r"\\?\{deep}") + "\0");
        let share = format!(r"\\host\share\{}\a.exe", "d".repeat(250));
        assert_eq!(text(&share), format!(r"\\?\UNC\{}", &share[2..]) + "\0");
        assert_eq!(text(&format!(r"\\?\{deep}")), format!(r"\\?\{deep}") + "\0");
    }

    #[test]
    fn a_program_in_a_deep_folder_is_replaced_too() {
        let dir = std::env::temp_dir()
            .join(format!("headroom-deep-{}", std::process::id()))
            .join("d".repeat(120))
            .join("e".repeat(120));
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("app.exe");
        assert!(exe.as_os_str().len() > 250);
        std::fs::write(&exe, b"old").unwrap();
        replace(&exe, b"new", 7, identity(&exe)).unwrap();
        assert_eq!(std::fs::read(&exe).unwrap(), b"new");
        let _ = std::fs::remove_dir_all(dir.parent().unwrap().parent().unwrap());
    }

    #[test]
    fn the_new_program_takes_the_place_and_the_old_one_is_kept_aside() {
        let dir = std::env::temp_dir().join(format!("headroom-replace-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let exe = dir.join("app.exe");
        std::fs::write(&exe, b"old").unwrap();
        replace(&exe, b"new", 7, identity(&exe)).unwrap();
        assert_eq!(std::fs::read(&exe).unwrap(), b"new");
        assert_eq!(std::fs::read(dir.join("app.exe.7.old")).unwrap(), b"old");
        assert!(!dir.join("app.exe.new").exists());
        assert!(
            !dacl_protected(&exe),
            "inherits from the folder, as the program before"
        );
        // A file already where the new one is written (maybe put by someone else): refused, and left as it was
        std::fs::write(dir.join("app.exe.new"), b"theirs").unwrap();
        assert_eq!(
            replace(&exe, b"newer", 9, identity(&exe)),
            Err(Failed::Folder)
        );
        assert_eq!(std::fs::read(&exe).unwrap(), b"new");
        assert_eq!(std::fs::read(dir.join("app.exe.new")).unwrap(), b"theirs");
        std::fs::remove_file(dir.join("app.exe.new")).unwrap();
        // Replaced since this app started (another copy switched first): not switched back
        let started = identity(&exe);
        std::thread::sleep(std::time::Duration::from_millis(20));
        let _ = std::fs::rename(&exe, dir.join("app.exe.10.old"));
        std::fs::write(&exe, b"theirs, newer").unwrap();
        assert_eq!(replace(&exe, b"older", 11, started), Err(Failed::Changed));
        assert_eq!(std::fs::read(&exe).unwrap(), b"theirs, newer");
        assert!(!dir.join("app.exe.new").exists());
        // It can't be renamed aside (here: it isn't there): nothing is left behind
        let gone = dir.join("gone.exe");
        assert_eq!(
            replace(&gone, b"new", 8, Some((0, 0, 0))),
            Err(Failed::Changed)
        );
        assert!(!dir.join("gone.exe.new").exists());
        assert!(!gone.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
