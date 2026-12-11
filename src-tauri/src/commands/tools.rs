use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

use futures_util::{stream, StreamExt};
use serde::{Deserialize, Serialize};
use tauri::{Manager, State, WebviewWindow};
use uuid::Uuid;

use crate::error::{AppError, AppResult};
use crate::state::AppState;
use crate::tools::{files::Workspace, mcp, web};

#[tauri::command]
pub fn workspace_get(state: State<'_, AppState>) -> AppResult<Option<String>> {
    state.db.tool_setting("workspace")
}

#[tauri::command]
pub fn workspace_set(
    path: Option<String>,
    state: State<'_, AppState>,
) -> AppResult<Option<String>> {
    if let Some(path) = &path {
        Workspace::open(Path::new(path))?;
    }
    state.db.set_tool_setting("workspace", path.as_deref())?;
    Ok(path)
}

#[tauri::command]
pub fn fs_rollback_edit(edit_id: String, state: State<'_, AppState>) -> AppResult<()> {
    state.tools.rollback(&edit_id)
}

#[tauri::command]
pub fn chat_tool_respond(
    stream_id: String,
    call_id: String,
    approve: bool,
    command: Option<String>,
    window: WebviewWindow,
    state: State<'_, AppState>,
) -> AppResult<()> {
    state
        .chat
        .respond(window.label(), &stream_id, &call_id, approve, command)
}

#[tauri::command]
pub fn web_search_settings_get(state: State<'_, AppState>) -> AppResult<Option<String>> {
    state.db.tool_setting("searxng")
}

#[tauri::command]
pub fn web_search_settings_set(
    searxng_url: Option<String>,
    state: State<'_, AppState>,
) -> AppResult<Option<String>> {
    let url = searxng_url.as_deref().map(web::search_base).transpose()?;
    state.db.set_tool_setting("searxng", url.as_deref())?;
    Ok(url)
}

#[derive(Deserialize, Serialize)]
#[serde(tag = "type", rename_all = "lowercase")]
enum McpTransport {
    Stdio {
        command: String,
        #[serde(default)]
        args: Vec<String>,
        #[serde(default)]
        env: BTreeMap<String, String>,
    },
    Http {
        url: String,
        #[serde(default)]
        headers: BTreeMap<String, String>,
    },
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct McpSave {
    id: Option<String>,
    name: String,
    enabled: bool,
    transport: McpTransport,
    #[serde(default)]
    allowed_tools: Vec<String>,
    token: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct McpView {
    id: String,
    name: String,
    enabled: bool,
    transport: McpTransport,
    allowed_tools: Vec<String>,
    tools: Vec<mcp::McpTool>,
    has_token: bool,
    status: &'static str,
    error: Option<String>,
}

#[tauri::command]
pub async fn mcp_list(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
) -> AppResult<Vec<McpView>> {
    let records = state.db.mcp_records()?;
    Ok(stream::iter(records)
        .map(|record| {
            let app = app.clone();
            async move { refresh(&app, record).await }
        })
        .buffered(4)
        .collect()
        .await)
}

#[tauri::command]
pub async fn mcp_save(request: McpSave, app: tauri::AppHandle) -> AppResult<McpView> {
    let record =
        super::providers::with_state(app.clone(), move |state| save(state, request)).await?;
    Ok(refresh(&app, record).await)
}

#[tauri::command]
pub async fn mcp_delete(id: String, app: tauri::AppHandle) -> AppResult<()> {
    super::providers::with_state(app, move |state| {
        let _guard = state.tools.lock_mcp()?;
        let record = state
            .db
            .mcp_records()?
            .into_iter()
            .find(|record| record.config.id == id);
        if let Some(record) = record {
            let account = record.secret_account();
            let previous = if record.config.transport == mcp::Transport::Http {
                state.secrets.get(&account)?
            } else {
                None
            };
            if previous.is_some() {
                state.secrets.delete(&account)?;
            }
            if let Err(error) = state.db.mcp_delete_record(&id) {
                if let Some(token) = previous.as_deref() {
                    state.secrets.set(&account, token)?;
                }
                return Err(error);
            }
        }
        Ok(())
    })
    .await
}

fn invalid(message: &str) -> AppError {
    AppError::new("mcp_invalid", message, false)
}

fn save(state: &AppState, request: McpSave) -> AppResult<mcp::Record> {
    let _guard = state.tools.lock_mcp()?;
    let records = state.db.mcp_records()?;
    let existing = match request.id {
        Some(id) => Some(
            records
                .iter()
                .find(|record| record.config.id == id)
                .ok_or_else(|| invalid("MCP server no longer exists"))?,
        ),
        None if records.len() >= 32 => {
            return Err(invalid("At most 32 MCP servers may be configured"))
        }
        None => None,
    };
    let mut record = mcp::Record {
        revision: crate::db::now_ms()
            .max(existing.map_or(0, |existing| existing.revision.saturating_add(1))),
        config: mcp::Config {
            id: existing
                .map(|record| record.config.id.clone())
                .unwrap_or_else(|| Uuid::new_v4().to_string()),
            name: request.name.trim().into(),
            enabled: request.enabled,
            allowed_tools: request.allowed_tools,
            ..Default::default()
        },
        ..Default::default()
    };
    match request.transport {
        McpTransport::Stdio { command, args, env } => {
            record.config.command = Some(command.trim().into());
            record.config.args = args;
            record.env = env;
        }
        McpTransport::Http { url, headers } => {
            record.config.transport = mcp::Transport::Http;
            record.config.url = Some(url.trim().into());
            record.headers = headers;
        }
    }
    record.validate()?;
    let account = record.secret_account();
    let previous =
        if existing.is_some_and(|existing| existing.config.transport == mcp::Transport::Http) {
            state.secrets.get(&account)?
        } else {
            None
        };
    let same_endpoint = existing.is_some_and(|existing| {
        existing.config.transport == record.config.transport
            && existing.config.url == record.config.url
            && existing.config.command == record.config.command
            && existing.config.args == record.config.args
            && existing.env == record.env
            && existing.headers == record.headers
    });
    if same_endpoint {
        record.tools.clone_from(&existing.unwrap().tools);
    }
    let token = if record.config.transport == mcp::Transport::Http {
        request
            .token
            .as_deref()
            .map(str::trim)
            .or({
                if same_endpoint {
                    previous.as_deref()
                } else {
                    None
                }
            })
            .filter(|token| !token.is_empty())
    } else {
        None
    };
    if let Some(token) = token {
        if token.len() > 8192 || reqwest::header::HeaderValue::from_str(token).is_err() {
            return Err(invalid("Invalid MCP authentication token"));
        }
        let url = reqwest::Url::parse(record.config.url.as_deref().unwrap_or_default())
            .map_err(|_| invalid("Invalid MCP server URL"))?;
        let literal_loopback = url
            .host_str()
            .and_then(|host| {
                host.trim_matches(['[', ']'])
                    .parse::<std::net::IpAddr>()
                    .ok()
            })
            .is_some_and(|ip| ip.is_loopback());
        if url.scheme() != "https" && !literal_loopback {
            return Err(invalid(
                "Authenticated MCP endpoints must use HTTPS or a literal loopback address",
            ));
        }
    }
    if token != previous.as_deref() {
        write_token(state, &account, token)?;
    }
    if let Err(error) = state.db.mcp_save_record(&record) {
        if token != previous.as_deref() {
            write_token(state, &account, previous.as_deref())?;
        }
        return Err(error);
    }
    Ok(record)
}

fn write_token(state: &AppState, account: &str, token: Option<&str>) -> AppResult<()> {
    match token {
        Some(token) => state.secrets.set(account, token),
        None => state.secrets.delete(account),
    }
}

async fn refresh(app: &tauri::AppHandle, mut record: mcp::Record) -> McpView {
    let account = record.secret_account();
    let id = record.config.id.clone();
    let revision = record.revision;
    let http = record.config.transport == mcp::Transport::Http;
    let token = super::providers::with_state(app.clone(), move |state| {
        let _guard = state.tools.lock_mcp()?;
        if !state
            .db
            .mcp_records()?
            .iter()
            .any(|entry| entry.config.id == id && entry.revision == revision)
        {
            return Err(invalid("The MCP configuration changed"));
        }
        if http {
            state.secrets.get(&account)
        } else {
            Ok(None)
        }
    })
    .await;
    let mut has_token = false;
    let result = async {
        let token = token?;
        has_token = token.is_some();
        if !record.config.enabled {
            return Ok("disabled");
        }
        let tools = app
            .state::<AppState>()
            .tools
            .run_mcp(|operation| async {
                tokio::time::timeout(Duration::from_secs(30), async {
                    let mut session = record.connect(token.as_deref(), operation).await?;
                    let tools = session.list().await;
                    session.close().await;
                    tools
                })
                .await
                .map_err(|_| invalid("MCP discovery timed out"))?
            })
            .await?;
        if !app.state::<AppState>().db.mcp_set_tools(&record, &tools)? {
            return Err(invalid("The MCP configuration changed during discovery"));
        }
        record.tools = tools;
        Ok("connected")
    }
    .await;
    let (status, error) = match result {
        Ok(status) => (status, None),
        Err(error) => {
            if record.config.enabled && error.code != "app_shutting_down" {
                let _ = app.state::<AppState>().db.mcp_set_tools(&record, &[]);
                record.tools.clear();
            }
            ("error", Some(error.message))
        }
    };
    let config = record.config;
    let transport = match config.transport {
        mcp::Transport::Stdio => McpTransport::Stdio {
            command: config.command.unwrap_or_default(),
            args: config.args,
            env: record.env,
        },
        mcp::Transport::Http => McpTransport::Http {
            url: config.url.unwrap_or_default(),
            headers: record.headers,
        },
    };
    McpView {
        id: config.id,
        name: config.name,
        enabled: config.enabled,
        transport,
        allowed_tools: config.allowed_tools,
        tools: record.tools,
        has_token,
        status,
        error,
    }
}
