use std::io;
use std::mem::{size_of, size_of_val};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::Path;
use std::ptr::null_mut;

use anyhow::{Context, Result, bail, ensure};
use serde::{Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::windows::named_pipe::{
    ClientOptions, NamedPipeClient, NamedPipeServer, ServerOptions,
};
use windows_sys::Win32::Foundation::{HANDLE, LocalFree};
use windows_sys::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, GetSecurityInfo,
    SDDL_REVISION_1, SE_KERNEL_OBJECT,
};
use windows_sys::Win32::Security::{
    GetTokenInformation, OWNER_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID,
    SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER, TokenUser,
};
use windows_sys::Win32::Storage::FileSystem::SECURITY_IDENTIFICATION;
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

const MAX_FRAME: usize = 128 * 1024;

pub struct Endpoint {
    name: String,
    sid: String,
}

impl Endpoint {
    pub fn new(data: &Path) -> Result<Self> {
        let sid = current_user_sid()?;
        let digest = Sha256::digest(data.to_string_lossy().to_lowercase().as_bytes());
        let digest =
            base64::Engine::encode(&base64::engine::general_purpose::URL_SAFE_NO_PAD, digest);
        let name = format!(r"\\.\pipe\LanFileShare.Mcp.v1.{sid}.{digest}");
        Ok(Self { name, sid })
    }

    pub fn listen(&self, first: bool) -> Result<NamedPipeServer> {
        // The pipe is eligible only for this login's user SID, never Everyone or remote users.
        let sddl = super::wide(&format!("O:{0}D:P(A;;GA;;;{0})", self.sid));
        let mut descriptor: PSECURITY_DESCRIPTOR = null_mut();
        let ok = unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl.as_ptr(),
                SDDL_REVISION_1,
                &mut descriptor,
                null_mut(),
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error()).context("无法设置 MCP 管道权限");
        }
        let descriptor = LocalMemory(descriptor);
        let mut security = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: descriptor.0,
            bInheritHandle: 0,
        };
        // The security descriptor and attributes outlive the synchronous CreateNamedPipe call.
        unsafe {
            ServerOptions::new()
                .first_pipe_instance(first)
                .reject_remote_clients(true)
                .create_with_security_attributes_raw(
                    &self.name,
                    (&mut security as *mut SECURITY_ATTRIBUTES).cast(),
                )
        }
        .context("无法创建 Lan File Share MCP 管道")
    }

    pub fn connect(&self) -> Result<NamedPipeClient> {
        let client = match ClientOptions::new()
            .security_qos_flags(SECURITY_IDENTIFICATION)
            .open(&self.name)
        {
            Ok(client) => client,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                bail!("请先打开 Windows 版 Lan File Share（可留在托盘）")
            }
            Err(e) => return Err(e).context("无法连接 Lan File Share 的本机 MCP 管道"),
        };
        // Refuse an endpoint squatted by another user before sending filenames or device IDs.
        let mut owner: PSID = null_mut();
        let mut descriptor: PSECURITY_DESCRIPTOR = null_mut();
        let code = unsafe {
            GetSecurityInfo(
                client.as_raw_handle(),
                SE_KERNEL_OBJECT,
                OWNER_SECURITY_INFORMATION,
                &mut owner,
                null_mut(),
                null_mut(),
                null_mut(),
                &mut descriptor,
            )
        };
        if code != 0 {
            return Err(io::Error::from_raw_os_error(code as i32))
                .context("无法验证本机 MCP 管道的所有者");
        }
        let _descriptor = LocalMemory(descriptor);
        ensure!(
            sid_string(owner)? == self.sid,
            "本机 MCP 管道不属于当前用户"
        );
        Ok(client)
    }
}

fn current_user_sid() -> Result<String> {
    let mut raw: HANDLE = null_mut();
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut raw) } == 0 {
        return Err(io::Error::last_os_error()).context("无法读取当前 Windows 用户");
    }
    let token = unsafe { OwnedHandle::from_raw_handle(raw) };
    let mut bytes = 0;
    unsafe { GetTokenInformation(token.as_raw_handle(), TokenUser, null_mut(), 0, &mut bytes) };
    ensure!(
        bytes as usize >= size_of::<TOKEN_USER>(),
        "Windows 用户身份无效"
    );
    // Allocate aligned storage for TOKEN_USER and the SID to which it points.
    let mut buffer = vec![0usize; (bytes as usize).div_ceil(size_of::<usize>())];
    let data = buffer.as_mut_ptr();
    if unsafe {
        GetTokenInformation(
            token.as_raw_handle(),
            TokenUser,
            data.cast(),
            size_of_val(buffer.as_slice()) as u32,
            &mut bytes,
        )
    } == 0
    {
        return Err(io::Error::last_os_error()).context("无法读取当前 Windows 用户身份");
    }
    sid_string(unsafe { (*data.cast::<TOKEN_USER>()).User.Sid })
}

fn sid_string(sid: PSID) -> Result<String> {
    ensure!(!sid.is_null(), "Windows 用户 SID 缺失");
    let mut raw = null_mut();
    if unsafe { ConvertSidToStringSidW(sid, &mut raw) } == 0 {
        return Err(io::Error::last_os_error()).context("无法转换 Windows 用户 SID");
    }
    let _memory = LocalMemory(raw.cast());
    let length = (0..).find(|i| unsafe { *raw.add(*i) } == 0).unwrap();
    Ok(String::from_utf16(unsafe {
        std::slice::from_raw_parts(raw, length)
    })?)
}

struct LocalMemory(PSECURITY_DESCRIPTOR);

impl Drop for LocalMemory {
    fn drop(&mut self) {
        unsafe { LocalFree(self.0) };
    }
}

pub async fn write(stream: &mut (impl AsyncWrite + Unpin), value: &impl Serialize) -> Result<()> {
    let bytes = serde_json::to_vec(value)?;
    ensure!(bytes.len() <= MAX_FRAME, "MCP 消息过大");
    stream.write_u32_le(bytes.len() as u32).await?;
    stream.write_all(&bytes).await?;
    Ok(())
}

pub async fn read<T: DeserializeOwned>(stream: &mut (impl AsyncRead + Unpin)) -> Result<T> {
    let length = stream.read_u32_le().await? as usize;
    ensure!(length <= MAX_FRAME, "MCP 消息过大");
    let mut bytes = vec![0; length];
    stream.read_exact(&mut bytes).await?;
    Ok(serde_json::from_slice(&bytes)?)
}
