//! Small platform and wire helpers shared by the engine.

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;

pub const B64: base64::engine::GeneralPurpose = URL_SAFE_NO_PAD;

pub fn b64_encode(bytes: &[u8]) -> String {
    B64.encode(bytes)
}

pub fn b64_decode(text: &str) -> Result<Vec<u8>> {
    if text.contains('=') {
        bail!("base64url value must not contain padding");
    }
    B64.decode(text.as_bytes())
        .context("invalid base64url value")
}

pub fn hex_lower(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(HEX[(byte >> 4) as usize] as char);
        out.push(HEX[(byte & 0x0f) as usize] as char);
    }
    out
}

#[cfg(test)]
pub fn decode_hex(text: &str) -> Option<Vec<u8>> {
    if text.len() % 2 != 0 {
        return None;
    }
    let mut out = Vec::with_capacity(text.len() / 2);
    let bytes = text.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        let high = hex_value(bytes[index])?;
        let low = hex_value(bytes[index + 1])?;
        out.push((high << 4) | low);
        index += 2;
    }
    Some(out)
}

#[cfg(test)]
fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        _ => None,
    }
}

pub fn is_lower_hex_64(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

pub fn is_lower_hex_32(text: &str) -> bool {
    text.len() == 32 && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

pub fn random_bytes(length: usize) -> Result<Vec<u8>> {
    let mut bytes = vec![0u8; length];
    getrandom::fill(&mut bytes)
        .map_err(|error| anyhow::anyhow!("no system randomness: {error}"))?;
    Ok(bytes)
}

pub fn random_hex(bytes: usize) -> Result<String> {
    Ok(hex_lower(&random_bytes(bytes)?))
}

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis().min(u128::from(u64::MAX)) as u64)
        .unwrap_or(0)
}

pub fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    let mut difference = 0u8;
    for (a, b) in left.iter().zip(right) {
        difference |= a ^ b;
    }
    difference == 0
}

/// A display name is cosmetic. Peer names are never used for authorization.
pub fn sanitize_name(input: &str) -> String {
    let mut out = String::new();
    for character in input.chars() {
        if character.is_control() {
            continue;
        }
        out.push(character);
        if out.chars().count() >= 64 {
            break;
        }
    }
    let trimmed = out.trim();
    if trimmed.is_empty() {
        "Windows 设备".to_string()
    } else {
        trimmed.to_string()
    }
}

/// Validates a transfer filename as exactly one safe basename.
///
/// It deliberately rejects rather than rewrites: a peer-controlled name must
/// never be able to escape the receive directory or alias a device path.
pub fn validate_basename(name: &str) -> Result<()> {
    if name.is_empty() {
        bail!("文件名为空");
    }
    if name == "." || name == ".." {
        bail!("文件名为目录引用");
    }
    if name.chars().count() > 200 {
        bail!("文件名过长");
    }
    if name.ends_with('.') || name.ends_with(' ') {
        bail!("文件名不能以点或空格结尾");
    }
    for character in name.chars() {
        let code = character as u32;
        if code < 0x20
            || matches!(
                character,
                '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*'
            )
        {
            bail!("文件名包含 Windows 不允许的字符");
        }
    }
    let stem = name
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end_matches(' ')
        .to_ascii_uppercase();
    const RESERVED: &[&str] = &[
        "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
        "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9", "CONIN$",
        "CONOUT$",
    ];
    if RESERVED.iter().any(|reserved| *reserved == stem) {
        bail!("文件名是 Windows 保留名称");
    }
    Ok(())
}

pub fn file_name_of(path: &Path) -> Result<String> {
    let name = path
        .file_name()
        .and_then(|value| value.to_str())
        .ok_or_else(|| anyhow::anyhow!("无法读取文件名"))?;
    validate_basename(name)?;
    Ok(name.to_string())
}

/// Returns a path in `directory` that does not exist yet, appending " (n)".
pub fn unique_destination(directory: &Path, name: &str) -> Result<PathBuf> {
    let candidate = directory.join(name);
    if !candidate.exists() {
        return Ok(candidate);
    }
    let (stem, extension) = split_name(name);
    for index in 1..=9999u32 {
        let candidate = directory.join(format!("{stem} ({index}){extension}"));
        if !candidate.exists() {
            return Ok(candidate);
        }
    }
    bail!("同名文件过多，无法选择保存名称")
}

fn split_name(name: &str) -> (&str, &str) {
    match name.rfind('.') {
        Some(index) if index > 0 && index + 1 < name.len() => (&name[..index], &name[index..]),
        _ => (name, ""),
    }
}

fn parent_directory(path: &Path) -> &Path {
    path.parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
}

fn resolve_parent(path: &Path) -> io::Result<PathBuf> {
    let name = path
        .file_name()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "missing filename"))?;
    Ok(parent_directory(path).canonicalize()?.join(name))
}

/// Writes a file by replacing an existing file atomically where the platform
/// permits it. Used for small JSON state files, never for received payloads.
pub fn atomic_write(path: &Path, bytes: &[u8]) -> Result<()> {
    let parent = parent_directory(path);
    fs::create_dir_all(parent).with_context(|| format!("无法创建目录 {}", parent.display()))?;
    // Windows may redirect a logical AppData path to another volume. Open
    // both names through the resolved parent so the rename stays on it.
    let destination =
        resolve_parent(path).with_context(|| format!("无法解析目录 {}", parent.display()))?;
    let temporary = destination.with_file_name(format!(".lanfile-state-{}.tmp", random_hex(12)?));
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temporary)
        .with_context(|| format!("无法创建 {} 的临时文件", path.display()))?;
    let write = file.write_all(bytes).and_then(|_| file.sync_all());
    drop(file);
    let result = write.and_then(|()| replace_file(&temporary, &destination));
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result.with_context(|| format!("无法更新 {}", path.display()))
}

pub fn read_json_file<T: serde::de::DeserializeOwned>(path: &Path) -> Result<Option<T>> {
    match fs::read(path) {
        Ok(bytes) => {
            let value = serde_json::from_slice(&bytes)
                .with_context(|| format!("无法解析 {}", path.display()))?;
            Ok(Some(value))
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error).with_context(|| format!("无法读取 {}", path.display())),
    }
}

pub fn write_json_file<T: serde::Serialize>(path: &Path, value: &T) -> Result<()> {
    let bytes = serde_json::to_vec_pretty(value)?;
    atomic_write(path, &bytes)
}

/// Renames without replacing an existing destination.
pub fn move_no_replace(from: &Path, to: &Path) -> io::Result<()> {
    #[cfg(windows)]
    {
        // Receive staging and its final name are siblings, including in a
        // redirected receive folder. Resolve the parent, not either filename.
        let from = wide_path(&resolve_parent(from)?);
        let to = wide_path(&resolve_parent(to)?);
        let ok = unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), MOVEFILE_WRITE_THROUGH) };
        if ok == 0 {
            let error = io::Error::last_os_error();
            if matches!(error.raw_os_error(), Some(183 | 80)) {
                return Err(io::Error::new(io::ErrorKind::AlreadyExists, error));
            }
            return Err(error);
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        if to.exists() {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "destination exists",
            ));
        }
        fs::rename(from, to)
    }
}

fn replace_file(from: &Path, to: &Path) -> io::Result<()> {
    #[cfg(windows)]
    {
        let from = wide_path(from);
        let to = wide_path(to);
        let ok = unsafe {
            MoveFileExW(
                from.as_ptr(),
                to.as_ptr(),
                MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        fs::rename(from, to)
    }
}

pub fn available_space(path: &Path) -> Option<u64> {
    #[cfg(windows)]
    {
        let path = wide_path(path);
        let mut available: u64 = 0;
        let mut total: u64 = 0;
        let mut total_free: u64 = 0;
        let ok = unsafe {
            GetDiskFreeSpaceExW(path.as_ptr(), &mut available, &mut total, &mut total_free)
        };
        (ok != 0).then_some(available)
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        None
    }
}

/// Maps a Windows storage error to the protocol's `no_space` category.
pub fn is_no_space(error: &io::Error) -> bool {
    matches!(error.raw_os_error(), Some(112 | 39))
}

#[cfg(windows)]
fn wide_path(path: &Path) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    path.as_os_str().encode_wide().chain(Some(0)).collect()
}

#[cfg(windows)]
const MOVEFILE_REPLACE_EXISTING: u32 = 0x1;
#[cfg(windows)]
const MOVEFILE_WRITE_THROUGH: u32 = 0x8;

#[cfg(windows)]
#[link(name = "kernel32", kind = "raw-dylib")]
unsafe extern "system" {
    fn MoveFileExW(existing_file_name: *const u16, new_file_name: *const u16, flags: u32) -> i32;
    fn GetDiskFreeSpaceExW(
        directory_name: *const u16,
        free_bytes_available_to_caller: *mut u64,
        total_number_of_bytes: *mut u64,
        total_number_of_free_bytes: *mut u64,
    ) -> i32;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_traversal_and_device_names() {
        for name in [
            "",
            ".",
            "..",
            "a/b",
            "a\\b",
            "C:name",
            "CON",
            "con.txt",
            "LPT9.log",
            "trail.",
            "trail ",
            "bad?.txt",
            "bad\u{0}.txt",
        ] {
            assert!(validate_basename(name).is_err(), "accepted {name:?}");
        }
        for name in ["report 2026.pdf", ".hidden", "a", "a.b.c", "中文名.txt"] {
            assert!(validate_basename(name).is_ok(), "rejected {name:?}");
        }
    }

    #[test]
    fn base64_rejects_padding() {
        assert!(b64_decode("YQ==").is_err());
        assert_eq!(b64_decode("YQ").unwrap(), b"a");
    }

    #[test]
    fn hex_round_trip() {
        let bytes = [0u8, 1, 0xab, 0xff];
        assert_eq!(decode_hex(&hex_lower(&bytes)).unwrap(), bytes);
        assert!(decode_hex("ABC").is_none());
        assert!(decode_hex("AB").is_none());
    }

    #[test]
    fn atomic_write_creates_and_replaces_state_without_leaving_a_temp_file() {
        let directory = std::env::temp_dir().join(format!("lfs-state-{}", random_hex(12).unwrap()));
        let path = directory.join("新目录").join("settings.json");
        atomic_write(&path, b"first").unwrap();
        atomic_write(&path, b"second").unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"second");
        assert_eq!(fs::read_dir(path.parent().unwrap()).unwrap().count(), 1);
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn unique_name_appends_suffix() {
        let directory = std::env::temp_dir().join(format!(
            "lfs-util-{}-{}",
            std::process::id(),
            random_hex(4).unwrap()
        ));
        fs::create_dir_all(&directory).unwrap();
        fs::write(directory.join("a.txt"), b"x").unwrap();
        let next = unique_destination(&directory, "a.txt").unwrap();
        assert_eq!(next.file_name().unwrap(), "a (1).txt");
        let _ = fs::remove_dir_all(directory);
    }
}
