#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::PathBuf;

use lan_file_share::local_mcp::{self, MAX_FILES};
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, Implementation,
    ListToolsResult, PaginatedRequestParams, ProtocolVersion, ServerCapabilities, ServerConfig,
    Tool, ToolAnnotations,
};
use rmcp::service::{RequestContext, RoleServer};
use rmcp::{ErrorData, ServerHandler, ServiceExt};
use serde_json::{Value, json};

const DEVICES: &str = "list_devices";
const SEND: &str = "send_files";
const STATUS: &str = "transfer_status";

struct Server(PathBuf);

impl ServerHandler for Server {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_protocol_version(ProtocolVersion::LATEST_WITH_INITIALIZE)
            .with_server_info(Implementation::new("lan-file-share", env!("CARGO_PKG_VERSION")))
            .with_instructions("本机 Windows 局域网文件直发。只在用户要求时发送明确指定的文件；先查设备，同名时向用户确认。发送必须在 Windows 应用确认，submitted 不是完成，只有 transfer_status 的 saved 才表示对方已保存。")
    }

    async fn list_tools(
        &self,
        _params: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        Ok(ListToolsResult::with_all_items(vec![
            tool(
                DEVICES,
                "列出已配对设备及其在线状态，返回发送所需的设备 ID。",
                json!({}),
                true,
            ),
            tool(
                SEND,
                "将用户明确指定的本机文件直发到已配对设备。Windows 会弹窗显示接收方和完整路径；请提醒用户及时确认。返回 submitted 和每个文件的任务 ID，不表示对方已保存。",
                json!({
                    "peer_id": {"type":"string", "pattern":"^[a-f0-9]{64}$", "description":"list_devices 返回的设备 ID"},
                    "paths": {"type":"array", "minItems":1, "maxItems":MAX_FILES, "items":{"type":"string", "description":"本机文件的绝对路径；不接受目录或通配符"}},
                }),
                false,
            ),
            tool(
                STATUS,
                "按 send_files 返回的任务 ID 查看各文件进度。saved 表示对方已保存；waiting 表示断线后等待恢复；not_found 不代表成功。",
                json!({
                    "transfer_ids": {"type":"array", "minItems":1, "maxItems":MAX_FILES, "items":{"type":"string", "pattern":"^[a-f0-9]{32}$"}},
                }),
                true,
            ),
        ]))
    }

    async fn call_tool(
        &self,
        params: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let action = match params.name.as_ref() {
            DEVICES => "devices",
            SEND => "send",
            STATUS => "status",
            _ => {
                return Err(ErrorData::invalid_params(
                    "未知的 Lan File Share 工具",
                    None,
                ));
            }
        };
        let mut args = params.arguments.unwrap_or_default();
        if args.insert("action".into(), action.into()).is_some() {
            return Err(ErrorData::invalid_params("不接受 action 参数", None));
        }
        let request = serde_json::from_value(Value::Object(args))
            .map_err(|error| ErrorData::invalid_params(error.to_string(), None))?;
        let result = tokio::select! {
            biased;
            _ = context.ct.cancelled() => CallToolResult::error(vec![ContentBlock::text("调用已取消")]),
            result = local_mcp::call(&self.0, request) => match result {
                Ok(value) => CallToolResult::structured(value),
                Err(error) => CallToolResult::error(vec![ContentBlock::text(format!("{error:#}"))]),
            },
        };
        Ok(result.into())
    }
}

fn tool(name: &'static str, description: &'static str, properties: Value, read_only: bool) -> Tool {
    let required = properties
        .as_object()
        .unwrap()
        .keys()
        .cloned()
        .collect::<Vec<_>>();
    let schema = json!({"type":"object", "properties":properties, "required":required, "additionalProperties":false});
    Tool::new(name, description, schema.as_object().unwrap().clone()).with_annotations(
        ToolAnnotations::new()
            .read_only(read_only)
            .destructive(false)
            .idempotent(read_only)
            .open_world(!read_only),
    )
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> anyhow::Result<()> {
    Server(local_mcp::data_dir())
        .serve(rmcp::transport::stdio())
        .await?
        .waiting()
        .await?;
    Ok(())
}
