//! 通过 WinHTTP 检查 GitHub 的正式发行版。下载由系统浏览器处理。

use std::ffi::c_void;
use std::io;
use std::ptr::{null, null_mut};

use anyhow::{Context, Result, anyhow, ensure};
use serde_json::Value;
use windows_sys::Win32::Networking::WinHttp::*;

use super::wide;

const REPOSITORY: &str = "KongMeng798/lan-file-share";
const ASSET: &str = "LanFileShare-Windows-x64.msi";
const MAX_RESPONSE: usize = 256 * 1024;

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

pub fn latest() -> Result<Option<String>> {
    let (status, response) = release_response().context("无法连接 GitHub，请检查网络后重试")?;
    match status {
        200 => {
            newer_release(&serde_json::from_slice(&response).context("GitHub 版本信息无法读取")?)
        }
        404 => Err(anyhow!("GitHub 暂无正式发行版")),
        403 | 429 => Err(anyhow!("GitHub 暂时限制请求，请稍后重试")),
        _ => Err(anyhow!("GitHub 版本查询失败（HTTP {status}）")),
    }
}

pub fn download_url(tag: &str) -> String {
    format!("https://github.com/{REPOSITORY}/releases/download/{tag}/{ASSET}")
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

fn newer_release(response: &Value) -> Result<Option<String>> {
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
    let current = version(env!("CARGO_PKG_VERSION")).context("当前版本号无效")?;
    if released <= current {
        return Ok(None);
    }
    let has_asset = response["assets"].as_array().is_some_and(|assets| {
        assets.iter().any(|item| {
            item["name"].as_str() == Some(ASSET) && item["state"].as_str() == Some("uploaded")
        })
    });
    ensure!(has_asset, "发行版尚未上传 Windows 安装包");
    Ok(Some(tag.to_owned()))
}

fn release_response() -> Result<(u32, Vec<u8>)> {
    let agent = wide(concat!("LanFileShare/", env!("CARGO_PKG_VERSION")));
    let host = wide("api.github.com");
    let path = wide(&format!("/repos/{REPOSITORY}/releases/latest"));
    let accept = wide("Accept: application/vnd.github+json\r\n");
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
    let disable_redirects = WINHTTP_DISABLE_REDIRECTS;
    check(unsafe {
        WinHttpSetOption(
            request.0,
            WINHTTP_OPTION_DISABLE_FEATURE,
            (&disable_redirects as *const u32).cast(),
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
    let mut status_size = 4;
    check(unsafe {
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            null(),
            (&mut status as *mut u32).cast(),
            &mut status_size,
            null_mut(),
        )
    })?;
    let mut body = Vec::new();
    if status == 200 {
        let mut chunk = [0u8; 8192];
        loop {
            let mut read = 0;
            check(unsafe {
                WinHttpReadData(
                    request.0,
                    chunk.as_mut_ptr().cast(),
                    chunk.len() as u32,
                    &mut read,
                )
            })?;
            if read == 0 {
                break;
            }
            ensure!(
                body.len() + read as usize <= MAX_RESPONSE,
                "GitHub 版本信息过大"
            );
            body.extend_from_slice(&chunk[..read as usize]);
        }
    }
    Ok((status, body))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn newer_release_requires_stable_version_and_installer() {
        let mut release = json!({"tag_name": "v999.1.0", "prerelease": false, "draft": false,
            "assets": [{"name": ASSET, "state": "uploaded", "browser_download_url": "https://example.org/other.msi"}]});
        let tag = newer_release(&release).unwrap().unwrap();
        assert_eq!(
            download_url(&tag),
            format!("https://github.com/{REPOSITORY}/releases/download/v999.1.0/{ASSET}")
        );
        release["tag_name"] = json!(format!("v{}", env!("CARGO_PKG_VERSION")));
        assert_eq!(newer_release(&release).unwrap(), None);
        release["tag_name"] = json!("v999.1.0-rc1");
        assert!(newer_release(&release).is_err());
        release["tag_name"] = json!("v999.1.0");
        release["assets"][0]["state"] = json!("new");
        assert!(newer_release(&release).is_err());
    }
}
