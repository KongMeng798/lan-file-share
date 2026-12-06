//! Check and verify installers from the fixed GitHub repository, then hand off to MSI.

use std::ffi::c_void;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::{self, Command};
use std::ptr::{null, null_mut};

use anyhow::{Context, Result, anyhow, ensure};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_CANCELLED, ERROR_INVALID_PARAMETER, HANDLE, WAIT_OBJECT_0,
};
use windows_sys::Win32::Networking::WinHttp::*;
use windows_sys::Win32::System::Ole::{OleInitialize, OleUninitialize};
use windows_sys::Win32::System::Threading::{
    GetExitCodeProcess, OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject,
};
use windows_sys::Win32::UI::Shell::{
    SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

use super::wide;

const REPOSITORY: &str = "KongMeng798/lan-file-share";
const ASSET: &str = "LanFileShare-Windows-x64.msi";
const ASSET_HOST: &str = "release-assets.githubusercontent.com";
const MAX_RESPONSE: u64 = 256 * 1024;
const MAX_INSTALLER: u64 = 64 * 1024 * 1024;
const APPLY_ARG: &str = "--apply-update";

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Release {
    pub tag: String,
    size: u64,
    digest: String,
}

struct Handle(*mut c_void);

impl Handle {
    fn new(raw: *mut c_void) -> io::Result<Self> {
        if raw.is_null() {
            return Err(io::Error::last_os_error());
        }
        Ok(Self(raw))
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        unsafe { WinHttpCloseHandle(self.0) };
    }
}

fn check(ok: i32) -> io::Result<()> {
    if ok == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

pub fn latest() -> Result<Option<Release>> {
    fetch_latest(version(env!("CARGO_PKG_VERSION")).context("当前版本号无效")?)
}

fn fetch_latest(current: [u32; 3]) -> Result<Option<Release>> {
    let path = format!("/repos/{REPOSITORY}/releases/latest");
    let mut response = Response::get("api.github.com", &path, "application/vnd.github+json")
        .context("无法连接 GitHub，请检查网络后重试")?;
    match response.status {
        200 => {
            let mut body = Vec::new();
            (&mut response)
                .take(MAX_RESPONSE + 1)
                .read_to_end(&mut body)?;
            ensure!(body.len() as u64 <= MAX_RESPONSE, "GitHub 版本信息过大");
            newer_release(
                &serde_json::from_slice(&body).context("GitHub 版本信息无法读取")?,
                current,
            )
        }
        404 => Err(anyhow!("GitHub 暂无正式发行版")),
        403 | 429 => Err(anyhow!("GitHub 暂时限制请求，请稍后重试")),
        status => Err(anyhow!("GitHub 版本查询失败（HTTP {status}）")),
    }
}

fn version(text: &str) -> Option<[u32; 3]> {
    let mut parts = text.split('.');
    let mut version = [0; 3];
    for number in &mut version {
        let part = parts.next()?;
        *number = part.parse().ok()?;
        if part != number.to_string() {
            return None;
        }
    }
    parts.next().is_none().then_some(version)
}

fn newer_release(response: &Value, current: [u32; 3]) -> Result<Option<Release>> {
    ensure!(
        response["draft"].as_bool() == Some(false)
            && response["prerelease"].as_bool() == Some(false),
        "未找到正式发行版"
    );
    let tag = response["tag_name"].as_str().context("发行版缺少版本号")?;
    let released = tag
        .strip_prefix('v')
        .and_then(version)
        .context("发行版版本号无效")?;
    if released <= current {
        return Ok(None);
    }
    let asset = response["assets"]
        .as_array()
        .and_then(|assets| {
            assets.iter().find(|item| {
                item["name"].as_str() == Some(ASSET) && item["state"].as_str() == Some("uploaded")
            })
        })
        .context("发行版尚未上传 Windows 安装包")?;
    let size = asset["size"]
        .as_u64()
        .filter(|size| (1..=MAX_INSTALLER).contains(size))
        .context("发行版安装包大小无效")?;
    let digest = asset["digest"]
        .as_str()
        .and_then(|value| value.strip_prefix("sha256:"))
        .filter(|digest| digest.len() == 64 && digest.bytes().all(|b| b.is_ascii_hexdigit()))
        .context("发行版缺少有效的 SHA-256 校验值")?;
    Ok(Some(Release {
        tag: tag.to_owned(),
        size,
        digest: digest.to_ascii_lowercase(),
    }))
}

fn redirect_path(url: &str) -> Result<&str> {
    // Do not accept URLs from the release JSON, or follow redirects off GitHub's asset host.
    url.strip_prefix("https://release-assets.githubusercontent.com")
        .filter(|path| path.starts_with('/') && !path.contains(['\r', '\n', '\0', '#']))
        .context("安装包下载被重定向到非预期地址")
}

pub fn download(data: &Path, release: &Release) -> Result<()> {
    let path = format!("/{REPOSITORY}/releases/download/{}/{ASSET}", release.tag);
    let mut response = Response::get("github.com", &path, "application/octet-stream")?;
    if matches!(response.status, 301 | 302 | 303 | 307 | 308) {
        let url = response.location()?;
        response = Response::get(ASSET_HOST, redirect_path(&url)?, "application/octet-stream")?;
    }
    ensure!(
        response.status == 200,
        "GitHub 下载失败（HTTP {}）",
        response.status
    );
    let stage = data.join("update");
    fs::create_dir_all(&stage)?;
    let part = stage.join("installer.part");
    let result = (|| {
        let mut file = File::create(&part)?;
        io::copy(&mut response.take(release.size + 1), &mut file)?;
        file.flush()?;
        drop(file);
        validate_file(&part, release)?;
        fs::rename(&part, stage.join(ASSET))?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(part);
    }
    result
}

fn validate_file(path: &Path, release: &Release) -> Result<()> {
    let file = File::open(path).context("已下载的安装包不可用")?;
    verify(file, release)
}

fn verify(input: impl Read, release: &Release) -> Result<()> {
    ensure!(
        (1..=MAX_INSTALLER).contains(&release.size),
        "安装包大小无效"
    );
    let mut input = input.take(release.size + 1);
    let mut digest = Sha256::new();
    let mut buffer = [0; 8192];
    loop {
        let count = input.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        digest.update(&buffer[..count]);
    }
    ensure!(input.limit() == 1, "安装包大小不符，未安装");
    let actual: String = digest
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    ensure!(actual == release.digest, "安装包校验失败，未安装");
    Ok(())
}

pub fn start_install(data: &Path, release: &Release) -> Result<()> {
    let exe = std::env::current_exe()?;
    let helper = data.join("update").join("Apply Update.exe");
    fs::copy(&exe, &helper).context("无法准备更新程序")?;
    Command::new(&helper)
        .arg(APPLY_ARG)
        .arg(process::id().to_string())
        .arg(&exe)
        .arg(serde_json::to_string(release)?)
        .spawn()
        .context("无法启动更新程序")?;
    Ok(())
}

pub fn helper_mode() -> Option<Result<()>> {
    let mut args = std::env::args_os().skip(1);
    if args.next()?.to_str()? != APPLY_ARG {
        return None;
    }
    Some((|| {
        let pid = args
            .next()
            .and_then(|v| v.to_str()?.parse::<u32>().ok())
            .context("更新进程编号无效")?;
        let exe = PathBuf::from(args.next().context("更新缺少应用路径")?);
        let metadata = args.next().context("更新缺少校验信息")?;
        let release: Release = serde_json::from_str(metadata.to_str().context("更新信息无效")?)?;
        let helper = std::env::current_exe()?;
        let installer = helper.parent().context("无法定位安装包")?.join(ASSET);
        wait_for_exit(pid)?;
        let result = apply(&installer, &release);
        let _ = fs::remove_file(installer);
        // Reopen the old app too if MSI was cancelled or rolled back.
        let restart = Command::new(exe)
            .spawn()
            .context("请从开始菜单重新打开 Lan File Share");
        result.and(restart.map(|_| ()))
    })())
}

fn wait_for_exit(pid: u32) -> Result<()> {
    let handle = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, pid) };
    if handle.is_null() {
        let error = io::Error::last_os_error();
        // ERROR_INVALID_PARAMETER: the parent exited before the helper could open it.
        if error.raw_os_error() == Some(ERROR_INVALID_PARAMETER as i32) && pid != 0 {
            return Ok(());
        }
        return Err(error).context("无法等待应用退出");
    }
    let result = unsafe { WaitForSingleObject(handle, 60_000) };
    unsafe { CloseHandle(handle) };
    ensure!(result == WAIT_OBJECT_0, "应用尚未退出，未安装更新");
    Ok(())
}

fn apply(installer: &Path, release: &Release) -> Result<()> {
    validate_file(installer, release)?;
    // Keep the same internet-origin marking and shell checks as a browser download.
    let mut zone = installer.as_os_str().to_os_string();
    zone.push(":Zone.Identifier");
    fs::write(zone, b"[ZoneTransfer]\r\nZoneId=3\r\n").context("无法标记安装包的互联网来源")?;
    let handle = match open_installer(installer) {
        Ok(handle) => handle,
        Err(error) if error.raw_os_error() == Some(ERROR_CANCELLED as i32) => return Ok(()),
        Err(error) => return Err(error).context("无法打开 Windows 安装器"),
    };
    ensure!(!handle.is_null(), "无法取得安装结果，请从开始菜单核对版本");
    let result = unsafe { WaitForSingleObject(handle, u32::MAX) };
    let mut code = 0;
    let exit_code = check(unsafe { GetExitCodeProcess(handle, &mut code) });
    unsafe { CloseHandle(handle) };
    ensure!(result == WAIT_OBJECT_0, "无法等待 Windows 安装器完成");
    exit_code?;
    match code {
        0 | 1602 => Ok(()),
        3010 => Err(anyhow!("已安装更新，需重启 Windows 完成。")),
        _ => Err(anyhow!("Windows 安装器未完成更新（{code}）")),
    }
}

fn open_installer(installer: &Path) -> io::Result<HANDLE> {
    let path: Vec<u16> = installer.as_os_str().encode_wide().chain(Some(0)).collect();
    let verb = wide("open");
    let parameters = wide("/norestart");
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOASYNC | SEE_MASK_NOCLOSEPROCESS,
        lpVerb: verb.as_ptr(),
        lpFile: path.as_ptr(),
        lpParameters: parameters.as_ptr(),
        nShow: SW_SHOWNORMAL,
        ..Default::default()
    };
    let ole = unsafe { OleInitialize(null()) } >= 0;
    let result = check(unsafe { ShellExecuteExW(&mut info) });
    if ole {
        unsafe { OleUninitialize() };
    }
    result.map(|_| info.hProcess)
}

struct Response {
    request: Handle,
    _connection: Handle,
    _session: Handle,
    status: u32,
}

impl Response {
    fn get(host: &str, path: &str, accept: &str) -> Result<Self> {
        let agent = wide(concat!("LanFileShare/", env!("CARGO_PKG_VERSION")));
        let host = wide(host);
        let path = wide(path);
        let accept = wide(&format!(
            "Accept: {accept}\r\nAccept-Encoding: identity\r\n"
        ));
        let session = Handle::new(unsafe {
            WinHttpOpen(
                agent.as_ptr(),
                WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
                null(),
                null(),
                0,
            )
        })?;
        check(unsafe { WinHttpSetTimeouts(session.0, 5000, 10000, 10000, 10000) })?;
        let connection = Handle::new(unsafe { WinHttpConnect(session.0, host.as_ptr(), 443, 0) })?;
        let request = Handle::new(unsafe {
            WinHttpOpenRequest(
                connection.0,
                null(),
                path.as_ptr(),
                null(),
                null(),
                null(),
                WINHTTP_FLAG_SECURE,
            )
        })?;
        check(unsafe {
            WinHttpSetOption(
                request.0,
                WINHTTP_OPTION_DISABLE_FEATURE,
                (&WINHTTP_DISABLE_REDIRECTS as *const u32).cast(),
                4,
            )
        })?;
        check(unsafe {
            WinHttpSendRequest(
                request.0,
                accept.as_ptr(),
                accept.len() as u32 - 1,
                null(),
                0,
                0,
                0,
            )
        })?;
        check(unsafe { WinHttpReceiveResponse(request.0, null_mut()) })?;
        let mut status = 0u32;
        let mut size = 4;
        check(unsafe {
            WinHttpQueryHeaders(
                request.0,
                WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                null(),
                (&mut status as *mut u32).cast(),
                &mut size,
                null_mut(),
            )
        })?;
        Ok(Self {
            request,
            _connection: connection,
            _session: session,
            status,
        })
    }

    fn location(&self) -> Result<String> {
        let mut url = [0u16; 4096];
        let mut size = size_of_val(&url) as u32;
        check(unsafe {
            WinHttpQueryHeaders(
                self.request.0,
                WINHTTP_QUERY_LOCATION,
                null(),
                url.as_mut_ptr().cast(),
                &mut size,
                null_mut(),
            )
        })
        .context("无法读取 GitHub 下载地址")?;
        Ok(String::from_utf16(&url[..size as usize / 2])?)
    }
}

impl Read for Response {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        let mut count = 0;
        check(unsafe {
            WinHttpReadData(
                self.request.0,
                buf.as_mut_ptr().cast(),
                buf.len().min(u32::MAX as usize) as u32,
                &mut count,
            )
        })?;
        Ok(count as usize)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn newer_release_requires_stable_version_and_verified_installer_metadata() {
        let digest = "a".repeat(64);
        let mut release = json!({"tag_name": "v999.1.0", "prerelease": false, "draft": false,
            "assets": [{"name": ASSET, "state": "uploaded", "browser_download_url": "https://example.org/other.msi",
                        "size": 12, "digest": format!("sha256:{digest}")}]});
        let current = version(env!("CARGO_PKG_VERSION")).unwrap();
        let candidate = newer_release(&release, current).unwrap().unwrap();
        assert_eq!(candidate.tag, "v999.1.0");
        assert_eq!(candidate.digest, digest);
        release["tag_name"] = json!(format!("v{}", env!("CARGO_PKG_VERSION")));
        assert!(newer_release(&release, current).unwrap().is_none());
        release["tag_name"] = json!("v999.1.0-rc1");
        assert!(newer_release(&release, current).is_err());
        release["tag_name"] = json!("v999.1.0");
        for (key, invalid) in [
            ("state", json!("new")),
            ("size", json!(0)),
            ("digest", json!("sha256:bad")),
        ] {
            let mut malformed = release.clone();
            malformed["assets"][0][key] = invalid;
            assert!(newer_release(&malformed, current).is_err());
        }
    }

    #[test]
    #[ignore = "requires access to GitHub Releases; downloads but never runs the installer"]
    fn downloads_and_verifies_current_github_installer() {
        let release = fetch_latest([0, 0, 0]).unwrap().unwrap();
        let dir = std::env::temp_dir().join(format!("lanfile-update-check-{}", process::id()));
        fs::create_dir(&dir).unwrap();
        let result = download(&dir, &release)
            .and_then(|()| validate_file(&dir.join("update").join(ASSET), &release));
        fs::remove_dir_all(dir).unwrap();
        assert!(result.is_ok(), "{}: {result:#?}", release.tag);
    }

    #[test]
    fn installer_must_match_both_size_and_digest() {
        let release = Release {
            tag: "v999.1.0".into(),
            size: 3,
            digest: "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad".into(),
        };
        assert!(verify(&b"abc"[..], &release).is_ok());
        for bytes in [&b"ab"[..], &b"abcd"[..], &b"abd"[..]] {
            assert!(verify(bytes, &release).is_err());
        }
    }

    #[test]
    fn redirect_stays_on_the_github_asset_host() {
        assert_eq!(
            redirect_path("https://release-assets.githubusercontent.com/path?sig=abc").unwrap(),
            "/path?sig=abc"
        );
        for url in [
            "http://release-assets.githubusercontent.com/path",
            "https://release-assets.githubusercontent.com.evil.test/path",
            "https://release-assets.githubusercontent.com@evil.test/path",
        ] {
            assert!(redirect_path(url).is_err());
        }
    }
}
