//! `headroom update`: installs the newest release of the agent when asked (never on its own).
//!
//! - It asks GitHub which release is the newest (https, a small answer, a generic User-Agent, nothing about the user, their server
//!   or their token). `--check` only says whether a newer one is out.
//! - The package for this platform, its checksum record and the release's signature over that record are downloaded (addresses
//!   built from the checked version alone). The package is used only when the record is exactly the package's and the signature
//!   verifies with the release signing key built in here (the one in release-signing.pub.pem).
//! - It is unpacked with the system's `tar` into a new folder of this user's only in the system's temporary folder, and its
//!   `headroom` must say it is that version. A version that talks to the server with another protocol isn't installed this way:
//!   the server goes first, and a planned stop (whose new Worker refuses older agents, so it always comes with a new protocol)
//!   needs steps on every PC before the install (docs/install.md, section 4). The protocol is the new program's own answer, so it
//!   is covered by the signature and can't be skipped by going past a release.
//! - One update runs at a time (update.lock in HEADROOM_HOME), only from the installed `headroom`, and only while that is still
//!   the version this program is. The executables in use are copied to `previous/` in HEADROOM_HOME first (to go back:
//!   `previous/headroom install`).
//! - Then the new package's own `install` runs: it stops the agent (after its current fetch), copies the executables to `bin/`,
//!   registers autostart and starts the agent. On Windows this program is renamed aside first (a running program can't be
//!   replaced; the copy aside is deleted by a later update or install). If that install fails, the agent is put back as it was:
//!   started again when nothing was replaced, or the version before installed again from `previous/`.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use serde_json::Value;

const LATEST: &str = "https://api.github.com/repos/n3dypop/headroom/releases/latest";
const DOWNLOAD: &str = "https://github.com/n3dypop/headroom/releases/download/";
/// A release's answer is a few kilobytes
const MAX_ANSWER_BYTES: u64 = 64 * 1024;
/// The package is a few megabytes
const MAX_PACKAGE_BYTES: u64 = 64 * 1024 * 1024;
/// The record and its signature are a few dozen bytes
const MAX_RECORD_BYTES: u64 = 1024;
/// The folder in HEADROOM_HOME that keeps the executables an update replaced
pub const PREVIOUS_DIR: &str = "previous";
/// Held while an update runs (one at a time)
const UPDATE_LOCK: &str = "update.lock";

/// The release signing key's public half (P-256: X, then Y), as in release-signing.pub.pem at the repository's root
pub const PUBLIC_KEY: [u8; 64] = [
    0x58, 0x46, 0x7c, 0xca, 0xb7, 0x51, 0xf7, 0x11, 0x3c, 0xfb, 0xaf, 0xfb, 0xe8, 0x2f, 0x8e, 0x4d,
    0x53, 0x66, 0x72, 0x71, 0xc3, 0x3d, 0xdb, 0x21, 0x98, 0xb7, 0x15, 0x68, 0x95, 0x7b, 0xdb, 0xc3,
    0x26, 0xd7, 0x49, 0x9f, 0x14, 0x06, 0x2b, 0xd6, 0x5b, 0x55, 0x27, 0x57, 0xd5, 0x95, 0xb3, 0xaf,
    0x83, 0xb3, 0xcc, 0xca, 0x5b, 0x5b, 0x58, 0x3b, 0xa4, 0x97, 0x14, 0xa9, 0xec, 0x07, 0x20, 0x85,
];

/// A version: major, minor, patch
pub type Version = (u64, u64, u64);

/// "X.Y.Z" (digits only, nothing else)
pub fn parse_version(s: &str) -> Option<Version> {
    let mut parts = s.split('.');
    let mut num = || -> Option<u64> {
        let p = parts.next()?;
        if p.is_empty() || p.len() > 9 || !p.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        p.parse().ok()
    };
    let v = (num()?, num()?, num()?);
    parts.next().is_none().then_some(v)
}

pub fn own_version() -> Version {
    parse_version(env!("CARGO_PKG_VERSION")).expect("the package's version is X.Y.Z")
}

fn show((a, b, c): Version) -> String {
    format!("{a}.{b}.{c}")
}

/// The newest release in GitHub's answer when it is newer than `own`. A draft, a prerelease or a tag other than vX.Y.Z is left out
pub fn newer_release(answer: &Value, own: Version) -> Option<Version> {
    if answer.get("draft") != Some(&Value::Bool(false))
        || answer.get("prerelease") != Some(&Value::Bool(false))
    {
        return None;
    }
    let v = parse_version(answer.get("tag_name")?.as_str()?.strip_prefix('v')?)?;
    (v > own).then_some(v)
}

/// The agent's package of version `v` for an OS and CPU (Rust's names), or None where there is none
pub fn package_name_for(v: Version, os: &str, arch: &str) -> Option<String> {
    let platform = match (os, arch) {
        ("windows", "x86_64") => "windows-x64.zip",
        ("macos", "aarch64") => "macos-arm64.tar.gz",
        _ => return None,
    };
    Some(format!("headroom-{}-{platform}", show(v)))
}

pub fn package_name(v: Version) -> Option<String> {
    package_name_for(v, std::env::consts::OS, std::env::consts::ARCH)
}

/// The folder the package unpacks to (its name without the extension)
fn package_folder(name: &str) -> &str {
    name.trim_end_matches(".zip").trim_end_matches(".tar.gz")
}

pub fn sha256_hex(data: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(data)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Whether `record` (the .sha256 file's bytes) is exactly the record of `package` named `name`: "<sha256>  <name>", with or without
/// one final newline
pub fn record_matches(record: &[u8], package: &[u8], name: &str) -> bool {
    let line = format!("{}  {name}", sha256_hex(package));
    record == line.as_bytes() || record == format!("{line}\n").as_bytes()
}

/// Whether `der` (an ECDSA signature in DER, as OpenSSL writes it) is `key`'s (P-256, X then Y) over `message`, with SHA-256
pub fn signed_by(key: &[u8; 64], message: &[u8], der: &[u8]) -> bool {
    use p256::ecdsa::signature::Verifier;
    use p256::ecdsa::{Signature, VerifyingKey};
    let mut sec1 = [0u8; 65];
    sec1[0] = 0x04;
    sec1[1..].copy_from_slice(key);
    let (Ok(k), Ok(s)) = (
        VerifyingKey::from_sec1_bytes(&sec1),
        Signature::from_der(der),
    ) else {
        return false;
    };
    k.verify(message, &s).is_ok()
}

/// Whether a download is the package `name`: its record is the package's, and the release's signature over the record verifies
pub fn genuine(
    key: &[u8; 64],
    name: &str,
    package: &[u8],
    record: &[u8],
    signature: &[u8],
) -> bool {
    record_matches(record, package, name) && signed_by(key, record, signature)
}

/// One GET, at most `max` bytes. GitHub's downloads send it on to their file host: redirects are followed, https only
fn get(url: &str, max: u64) -> Result<Vec<u8>, String> {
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
        .user_agent("headroom-update")
        .build()
        .into();
    let response = agent
        .get(url)
        .header("Accept", "application/vnd.github+json")
        .call()
        .map_err(|e| format!("Couldn't reach GitHub ({e})"))?;
    if response.status().as_u16() != 200 {
        return Err(format!(
            "GitHub answered {} for {url}",
            response.status().as_u16()
        ));
    }
    response
        .into_body()
        .with_config()
        .limit(max)
        .read_to_vec()
        .map_err(|e| format!("Couldn't download {url} ({e})"))
}

fn exe(name: &str) -> String {
    if cfg!(windows) {
        format!("{name}.exe")
    } else {
        name.to_string()
    }
}

/// The system's tar (Windows 10 and later have one that also reads zip files)
fn tar() -> PathBuf {
    if cfg!(windows) {
        let root = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
        PathBuf::from(root).join("System32").join("tar.exe")
    } else {
        PathBuf::from("/usr/bin/tar")
    }
}

/// A new, empty folder only this user can write in, in the system's temporary folder (this user's own on Windows and macOS). On
/// macOS any access list it inherited is cleared and checked gone, with its owner and mode
fn new_private_dir() -> Result<PathBuf, String> {
    let path = std::env::temp_dir().join(format!("headroom-update-{}", crate::time::now_ms()));
    #[cfg_attr(not(unix), allow(unused_mut))]
    let mut b = std::fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        b.mode(0o700);
    }
    b.create(&path)
        .map_err(|e| format!("Cannot create {} ({e})", path.display()))?;
    if !private_and_empty(&path) {
        let _ = std::fs::remove_dir_all(&path);
        return Err(format!(
            "{} isn't a folder of this user's only, so the update wasn't unpacked there",
            path.display()
        ));
    }
    Ok(path)
}

#[cfg(target_os = "macos")]
fn private_and_empty(path: &Path) -> bool {
    use std::ffi::{CString, c_void};
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::MetadataExt;
    const ACL_TYPE_EXTENDED: u32 = 0x0000_0100;
    const ACL_FIRST_ENTRY: i32 = 0;
    unsafe extern "C" {
        fn acl_init(count: i32) -> *mut c_void;
        fn acl_set_file(path: *const std::ffi::c_char, kind: u32, acl: *mut c_void) -> i32;
        fn acl_get_file(path: *const std::ffi::c_char, kind: u32) -> *mut c_void;
        fn acl_get_entry(acl: *mut c_void, id: i32, entry: *mut *mut c_void) -> i32;
        fn acl_free(p: *mut c_void) -> i32;
        fn getuid() -> u32;
    }
    let Ok(c) = CString::new(path.as_os_str().as_bytes()) else {
        return false;
    };
    // SAFETY: `c` is a NUL-terminated path that lives through these calls; every ACL these functions return is freed once, and the
    // entry pointer is only written by acl_get_entry
    let no_acl = unsafe {
        let none = acl_init(0);
        if !none.is_null() {
            acl_set_file(c.as_ptr(), ACL_TYPE_EXTENDED, none);
            acl_free(none);
        }
        let acl = acl_get_file(c.as_ptr(), ACL_TYPE_EXTENDED);
        if acl.is_null() {
            true
        } else {
            let mut entry: *mut c_void = std::ptr::null_mut();
            let has_entry = acl_get_entry(acl, ACL_FIRST_ENTRY, &mut entry) == 0;
            acl_free(acl);
            !has_entry
        }
    };
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return false;
    };
    // SAFETY: getuid has no arguments and can't fail
    let me = unsafe { getuid() };
    no_acl
        && meta.is_dir()
        && meta.uid() == me
        && meta.mode() & 0o7777 == 0o700
        && std::fs::read_dir(path).is_ok_and(|mut d| d.next().is_none())
}

/// Windows: the folder is new (creating it fails if it exists) in this user's temporary folder, which only this user, the system
/// and administrators can open
#[cfg(not(target_os = "macos"))]
fn private_and_empty(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|m| m.is_dir())
        && std::fs::read_dir(path).is_ok_and(|mut d| d.next().is_none())
}

/// The copies of this program an earlier update renamed aside in `bin` (`headroom.exe.<ms>.old`), deleted when nothing holds them
pub fn remove_aside(bin: &Path) {
    let Ok(entries) = std::fs::read_dir(bin) else {
        return;
    };
    for e in entries.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let is_aside = name
            .strip_prefix(&format!("{}.", exe("headroom")))
            .and_then(|rest| rest.strip_suffix(".old"))
            .is_some_and(|ms| !ms.is_empty() && ms.bytes().all(|b| b.is_ascii_digit()));
        if is_aside {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/// The executables in use, copied to `previous/` (replacing what an earlier update kept there; each whole or not at all)
fn keep_previous(home: &Path) -> Result<PathBuf, String> {
    let bin = crate::install::bin_dir(home);
    let previous = home.join(PREVIOUS_DIR);
    std::fs::create_dir_all(&previous)
        .map_err(|e| format!("Cannot create {} ({e})", previous.display()))?;
    for name in ["headroom", "headroomw"] {
        let from = bin.join(exe(name));
        let to = previous.join(exe(name));
        let tmp = previous.join(format!("{}.new", exe(name)));
        std::fs::copy(&from, &tmp)
            .and_then(|_| std::fs::rename(&tmp, &to))
            .map_err(|e| {
                format!(
                    "Cannot keep {} in {} ({e})",
                    from.display(),
                    previous.display()
                )
            })?;
    }
    Ok(previous)
}

/// What `program --version` says it is ("headroom X.Y.Z")
fn version_of(program: &Path) -> Result<Version, String> {
    let says = Command::new(program)
        .arg("--version")
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("Couldn't run {} ({e})", program.display()))?;
    String::from_utf8_lossy(&says.stdout)
        .trim()
        .strip_prefix("headroom ")
        .and_then(parse_version)
        .ok_or_else(|| format!("{} didn't say its version", program.display()))
}

/// The protocol `program` talks to the server with (`headroom --protocol`)
fn protocol_of(program: &Path) -> Result<String, String> {
    let says = Command::new(program)
        .arg("--protocol")
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("Couldn't run {} ({e})", program.display()))?;
    let p = String::from_utf8_lossy(&says.stdout).trim().to_string();
    if !says.status.success() || p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit()) {
        return Err(format!("{} didn't say its protocol", program.display()));
    }
    Ok(p)
}

fn usage() -> i32 {
    eprintln!("Usage: headroom update [--check]");
    2
}

pub fn run(args: &[String], home: &Path) -> i32 {
    let check_only = match args {
        [] => false,
        [a] if a == "--check" => true,
        _ => return usage(),
    };
    match update(home, check_only) {
        Ok(lines) => {
            for l in lines {
                println!("{l}");
            }
            0
        }
        Err(e) => {
            eprintln!("{e}");
            1
        }
    }
}

fn update(home: &Path, check_only: bool) -> Result<Vec<String>, String> {
    crate::config::check_home(home)?;
    let own = own_version();
    let bin = crate::install::bin_dir(home);
    let installed = bin.join(exe("headroom"));
    if !check_only && !is_this_program(&installed) {
        return Err(format!(
            "Run the installed headroom to update it: {} update",
            installed.display()
        ));
    }
    let answer: Value = serde_json::from_slice(&get(LATEST, MAX_ANSWER_BYTES)?)
        .map_err(|_| "Couldn't read GitHub's answer".to_string())?;
    let Some(v) = newer_release(&answer, own) else {
        return Ok(vec![format!(
            "Headroom {} is the newest release",
            show(own)
        )]);
    };
    if check_only {
        return Ok(vec![format!(
            "Headroom {} is out (this is {}). Run headroom update to install it",
            show(v),
            show(own)
        )]);
    }
    let name = package_name(v)
        .ok_or("There is no package of the agent for this platform: build it from source")?;
    let base = format!("{DOWNLOAD}v{}/{name}", show(v));
    let package = get(&base, MAX_PACKAGE_BYTES)?;
    let record = get(&format!("{base}.sha256"), MAX_RECORD_BYTES)?;
    let signature = get(&format!("{base}.sha256.sig"), MAX_RECORD_BYTES)?;
    if !genuine(&PUBLIC_KEY, &name, &package, &record, &signature) {
        return Err("The download didn't carry the release's signature, so it wasn't used".into());
    }

    // One update at a time, and only over the version this program is (another update may have installed one meanwhile)
    let lock_path = home.join(UPDATE_LOCK);
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&lock_path)
        .map_err(|e| format!("Cannot open {} ({e})", lock_path.display()))?;
    if lock.try_lock().is_err() {
        return Err("Another update is running".into());
    }
    let now = version_of(&installed)?;
    if now != own {
        return Err(format!(
            "Headroom {} was installed meanwhile: run headroom update again",
            show(now)
        ));
    }
    remove_aside(&bin);
    let staging = new_private_dir()?;
    let result = install_from(home, &staging, &name, &package, v);
    let _ = std::fs::remove_dir_all(&staging);
    drop(lock);
    result
}

/// Unpacks the checked package in `staging`, checks its version and protocol, keeps the executables in use and runs its `install`;
/// if that fails, puts the agent back as it was
fn install_from(
    home: &Path,
    staging: &Path,
    name: &str,
    package: &[u8],
    v: Version,
) -> Result<Vec<String>, String> {
    let new = unpack(staging, name, package, v)?;
    let theirs = protocol_of(&new)?;
    if theirs != crate::push::AGENT_PROTOCOL {
        return Err(format!(
            "Headroom {} talks to the server with another protocol ({} → {theirs}): update by hand as in docs/install.md, section 4 (the server first, and a planned stop if the release asks for one)",
            show(v),
            crate::push::AGENT_PROTOCOL
        ));
    }
    let previous = keep_previous(home)?;
    let bin = crate::install::bin_dir(home);
    let installed = bin.join(exe("headroom"));
    // Windows can't replace a running program, but can rename it: this one (the installed one) is put aside
    let aside = if cfg!(windows) {
        let to = bin.join(format!("{}.{}.old", exe("headroom"), crate::time::now_ms()));
        std::fs::rename(&installed, &to)
            .map_err(|e| format!("Cannot rename {} ({e})", installed.display()))?;
        Some(to)
    } else {
        None
    };
    let ok = Command::new(&new)
        .arg("install")
        .current_dir(home)
        .status()
        .is_ok_and(|s| s.success());
    if ok {
        return Ok(vec![format!(
            "Updated Headroom to {} (the version before is kept in {})",
            show(v),
            previous.display()
        )]);
    }
    let failed = format!("Couldn't install Headroom {} (see above).", show(v));
    Err(match put_back(home, &previous, aside.as_deref()) {
        Ok(how) => format!("{failed} {how}"),
        Err(e) => format!(
            "{failed} {e}. The version before is kept in {}: run its headroom install",
            previous.display()
        ),
    })
}

/// After a failed install: when nothing in `bin` was replaced, this program goes back in place (Windows) and the agent is started
/// again (an install stopped it, or a stop it asked for may still end it); otherwise the version kept in `previous` is installed
/// again (its install stops, copies, registers and starts)
fn put_back(home: &Path, previous: &Path, aside: Option<&Path>) -> Result<String, String> {
    let bin = crate::install::bin_dir(home);
    let same = |name: &str, alt: Option<&Path>| {
        let kept = std::fs::read(previous.join(exe(name))).ok();
        let now = std::fs::read(bin.join(exe(name)))
            .ok()
            .or_else(|| alt.and_then(|a| std::fs::read(a).ok()));
        kept.is_some() && kept == now
    };
    let installed = bin.join(exe("headroom"));
    let unchanged = (installed.exists() || aside.is_some())
        && same("headroom", aside.filter(|_| !installed.exists()))
        && same("headroomw", None);
    if unchanged {
        if let Some(aside) = aside
            && !installed.exists()
        {
            std::fs::rename(aside, &installed)
                .map_err(|e| format!("Couldn't put {} back ({e})", installed.display()))?;
        }
        crate::install::start(home)?;
        return Ok("Nothing was replaced, and the agent runs as before".into());
    }
    let back = Command::new(previous.join(exe("headroom")))
        .arg("install")
        .current_dir(home)
        .status()
        .is_ok_and(|s| s.success());
    if !back {
        if let Some(aside) = aside
            && !installed.exists()
        {
            let _ = std::fs::rename(aside, &installed);
        }
        return Err("Going back didn't work either (see above)".into());
    }
    Ok("The version before was installed again".into())
}

/// Unpacks the checked package in `staging` with the system's tar; its `headroom` must say it is version `v`. Returns its path
fn unpack(staging: &Path, name: &str, package: &[u8], v: Version) -> Result<PathBuf, String> {
    let file = staging.join(name);
    std::fs::write(&file, package).map_err(|e| format!("Cannot write {} ({e})", file.display()))?;
    let unpacked = Command::new(tar())
        .arg(if name.ends_with(".zip") {
            "-xf"
        } else {
            "-xzf"
        })
        .arg(&file)
        .arg("-C")
        .arg(staging)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    if !unpacked {
        return Err("Couldn't unpack the package".into());
    }
    let new = staging.join(package_folder(name)).join(exe("headroom"));
    if version_of(&new).ok() != Some(v) {
        return Err("The package's program isn't the version it was named as".into());
    }
    Ok(new)
}

fn is_this_program(path: &Path) -> bool {
    match (
        std::env::current_exe().and_then(|p| p.canonicalize()),
        path.canonicalize(),
    ) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn hex(s: &str) -> Vec<u8> {
        (0..s.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
            .collect()
    }

    /// A key made for these tests only (its private half was thrown away), and a signature OpenSSL made with it
    /// (`openssl dgst -sha256 -sign`) over a record: the same as the desktop clients' tests
    fn fixture() -> ([u8; 64], Vec<u8>, &'static str) {
        let key = hex("96838cceec0685c1d71662080707c3b7afa89eaee8c3baeadffecc43e0bb430c7f6da345f289cba2c2d0cbf6d2f459e25ac3578d894d0fc74280b312a6a1ce08")
            .try_into()
            .unwrap();
        let sig = hex(
            "3046022100ac5110323c68f6298178385fa071a60887be07a85a38cf392a94c7be87ebbe23022100cd1c94028d9e615de6dd4ed5549a2554ac8309108b2e723d5618b8797aef1010",
        );
        (
            key,
            sig,
            "2af5a3454debc7ecbe934ba0ac5ab116a15f6573e292b8e671938b63b08489fc  headroom-desktop-9.9.9-windows-x64.exe",
        )
    }

    #[test]
    fn a_signature_by_openssl_verifies_only_for_its_record() {
        let (key, sig, record) = fixture();
        assert!(signed_by(&key, record.as_bytes(), &sig));
        assert!(!signed_by(&key, format!("{record}\n").as_bytes(), &sig));
        let mut changed = sig.clone();
        changed[10] ^= 1;
        assert!(!signed_by(&key, record.as_bytes(), &changed));
        let mut longer = sig.clone();
        longer.push(0);
        assert!(!signed_by(&key, record.as_bytes(), &longer));
        let mut other = key;
        other[63] ^= 1;
        assert!(!signed_by(&other, record.as_bytes(), &sig));
        assert!(!signed_by(&PUBLIC_KEY, record.as_bytes(), &sig));
    }

    #[test]
    fn the_record_must_be_the_packages_exactly() {
        let (key, sig, record) = fixture();
        let package = b"test exe";
        let name = "headroom-desktop-9.9.9-windows-x64.exe";
        assert!(record_matches(record.as_bytes(), package, name));
        assert!(
            record_matches(format!("{record}\n").as_bytes(), package, name),
            "as shasum writes it"
        );
        assert!(!record_matches(
            format!("{record}\n\n").as_bytes(),
            package,
            name
        ));
        assert!(!record_matches(record.as_bytes(), b"test exf", name));
        assert!(!record_matches(
            record.as_bytes(),
            package,
            "headroom-desktop-9.9.8-windows-x64.exe"
        ));
        assert!(!record_matches(
            record.to_uppercase().as_bytes(),
            package,
            name
        ));
        assert!(genuine(&key, name, package, record.as_bytes(), &sig));
        assert!(!genuine(&key, name, b"another", record.as_bytes(), &sig));
    }

    /// The key built in is the one in release-signing.pub.pem, which the Release workflow checks every signature with
    #[test]
    fn the_key_built_in_is_the_releases() {
        let pem = include_str!("../../release-signing.pub.pem");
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
    fn versions_are_three_numbers_only() {
        assert_eq!(parse_version("0.3.2"), Some((0, 3, 2)));
        assert_eq!(parse_version("10.0.12"), Some((10, 0, 12)));
        for bad in [
            "0.3",
            "0.3.2.1",
            "0.3.x",
            "0.3.-1",
            "0..2",
            " 0.3.2",
            "0.3.2-rc1",
            "+1.0.0",
        ] {
            assert_eq!(parse_version(bad), None, "{bad}");
        }
        assert_eq!(
            own_version(),
            parse_version(env!("CARGO_PKG_VERSION")).unwrap()
        );
    }

    #[test]
    fn only_a_newer_published_release_is_offered() {
        let rel = |tag: &str, body: &str| json!({ "tag_name": tag, "draft": false, "prerelease": false, "body": body });
        assert_eq!(
            newer_release(&rel("v0.3.3", "notes"), (0, 3, 2)),
            Some((0, 3, 3))
        );
        assert_eq!(
            newer_release(&rel("v1.0.0", ""), (0, 3, 2)),
            Some((1, 0, 0))
        );
        assert_eq!(newer_release(&rel("v0.3.2", ""), (0, 3, 2)), None);
        assert_eq!(newer_release(&rel("v0.3.1", ""), (0, 3, 2)), None);
        assert_eq!(newer_release(&rel("0.3.3", ""), (0, 3, 2)), None);
        assert_eq!(newer_release(&rel("v0.3.3-rc1", ""), (0, 3, 2)), None);
        let mut draft = rel("v0.3.3", "");
        draft["draft"] = json!(true);
        assert_eq!(newer_release(&draft, (0, 3, 2)), None);
        let mut pre = rel("v0.3.3", "");
        pre["prerelease"] = json!(true);
        assert_eq!(newer_release(&pre, (0, 3, 2)), None);
        assert_eq!(
            newer_release(&json!({ "tag_name": "v0.3.3" }), (0, 3, 2)),
            None
        );
    }

    #[test]
    fn the_package_is_named_from_the_version_and_platform_only() {
        assert_eq!(
            package_name_for((0, 3, 2), "windows", "x86_64").as_deref(),
            Some("headroom-0.3.2-windows-x64.zip")
        );
        assert_eq!(
            package_name_for((0, 3, 2), "macos", "aarch64").as_deref(),
            Some("headroom-0.3.2-macos-arm64.tar.gz")
        );
        assert_eq!(package_name_for((0, 3, 2), "macos", "x86_64"), None);
        assert_eq!(package_name_for((0, 3, 2), "linux", "x86_64"), None);
        assert_eq!(
            package_folder("headroom-0.3.2-windows-x64.zip"),
            "headroom-0.3.2-windows-x64"
        );
        assert_eq!(
            package_folder("headroom-0.3.2-macos-arm64.tar.gz"),
            "headroom-0.3.2-macos-arm64"
        );
    }

    /// The published 0.3.2 package checks out with the key built in, and unpacks to a program saying it is 0.3.2 (needs the
    /// network: cargo test -- --ignored)
    #[test]
    #[ignore]
    fn the_published_package_checks_out() {
        let v = (0, 3, 2);
        let name = package_name(v).unwrap();
        let base = format!("{DOWNLOAD}v0.3.2/{name}");
        let package = get(&base, MAX_PACKAGE_BYTES).unwrap();
        let record = get(&format!("{base}.sha256"), MAX_RECORD_BYTES).unwrap();
        let signature = get(&format!("{base}.sha256.sig"), MAX_RECORD_BYTES).unwrap();
        assert!(genuine(&PUBLIC_KEY, &name, &package, &record, &signature));
        let dir = new_private_dir().unwrap();
        assert!(unpack(&dir, &name, &package, v).unwrap().is_file());
        assert!(
            unpack(&dir, &name, &package, (0, 3, 3)).is_err(),
            "named as another version"
        );
        std::fs::remove_dir_all(&dir).unwrap();
        let answer: Value =
            serde_json::from_slice(&get(LATEST, MAX_ANSWER_BYTES).unwrap()).unwrap();
        assert!(newer_release(&answer, (0, 3, 1)).is_some());
    }

    #[test]
    fn the_unpacking_folder_is_new_private_and_empty() {
        let a = new_private_dir().unwrap();
        std::thread::sleep(Duration::from_millis(2));
        let b = new_private_dir().unwrap();
        assert_ne!(a, b);
        assert!(private_and_empty(&a));
        std::fs::write(a.join("x"), b"x").unwrap();
        assert!(!private_and_empty(&a), "not empty");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&b, std::fs::Permissions::from_mode(0o770)).unwrap();
            assert!(!private_and_empty(&b), "others may write");
        }
        for d in [a, b] {
            std::fs::remove_dir_all(d).unwrap();
        }
    }

    #[test]
    fn copies_renamed_aside_are_removed_and_nothing_else() {
        let dir = crate::test_util::TempHome::new("update-aside");
        let keep = [
            exe("headroom"),
            exe("headroomw"),
            format!("{}.new", exe("headroom")),
            format!("{}.x.old", exe("headroom")),
        ];
        let gone = format!("{}.1700000000000.old", exe("headroom"));
        for f in keep.iter().chain([&gone]) {
            std::fs::write(dir.join(f), b"x").unwrap();
        }
        remove_aside(&dir);
        assert!(!dir.join(&gone).exists());
        for f in &keep {
            assert!(dir.join(f).exists(), "{f}");
        }
    }
}
