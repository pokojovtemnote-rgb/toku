use std::collections::BTreeMap;
use std::process::Stdio;
use std::time::Duration;
use tokio::sync::OwnedRwLockReadGuard;

use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};

use super::process::{self, ProcessGroup};
use crate::error::{AppError, AppResult};

const REQUEST_TIMEOUT: Duration = Duration::from_secs(20);
const BODY_LIMIT: usize = 2 * 1024 * 1024;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Transport {
    #[default]
    Stdio,
    Http,
}

impl Transport {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Stdio => "stdio",
            Self::Http => "http",
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct Config {
    pub id: String,
    pub name: String,
    pub enabled: bool,
    pub transport: Transport,
    pub command: Option<String>,
    pub args: Vec<String>,
    pub url: Option<String>,
    pub allowed_tools: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct McpTool {
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub input_schema: Value,
}

#[derive(Clone, Default)]
pub(crate) struct Record {
    pub config: Config,
    pub env: BTreeMap<String, String>,
    pub headers: BTreeMap<String, String>,
    pub tools: Vec<McpTool>,
    pub revision: i64,
}

impl Record {
    pub(crate) fn secret_account(&self) -> String {
        format!("mcp:{}", self.config.id)
    }

    pub(crate) async fn connect(
        &self,
        token: Option<&str>,
        operation: OwnedRwLockReadGuard<()>,
    ) -> AppResult<Session> {
        Session::open(
            &self.config,
            token,
            &self.env,
            &self.headers,
            Some(operation),
        )
        .await
    }

    pub(crate) fn validate(&self) -> AppResult<()> {
        self.config.validate()?;
        if self.env.len() > 32 || self.headers.len() > 32 {
            return Err(invalid("Too many environment variables or HTTP headers"));
        }
        for (name, value) in &self.env {
            if name.is_empty()
                || name.len() > 128
                || name.contains(['=', '\0', '\r', '\n'])
                || value.len() > 4096
                || value.contains('\0')
            {
                return Err(invalid("Invalid MCP environment variable"));
            }
        }
        for (name, value) in &self.headers {
            let lower = name.to_ascii_lowercase();
            if matches!(
                lower.as_str(),
                "authorization"
                    | "proxy-authorization"
                    | "cookie"
                    | "host"
                    | "content-type"
                    | "accept"
                    | "content-length"
                    | "connection"
                    | "transfer-encoding"
                    | "upgrade"
                    | "x-api-key"
                    | "api-key"
            ) || lower.starts_with("mcp-")
                || lower.contains("token")
                || value.len() > 4096
                || reqwest::header::HeaderName::from_bytes(name.as_bytes()).is_err()
                || reqwest::header::HeaderValue::from_str(value).is_err()
            {
                return Err(invalid(
                    "Invalid or reserved MCP HTTP header; use the token field for credentials",
                ));
            }
        }
        Ok(())
    }
}

fn error(message: impl Into<String>) -> AppError {
    AppError::new("mcp_error", message, true)
}

fn invalid(message: &str) -> AppError {
    AppError::new("mcp_invalid", message, false)
}

fn check_text(value: &str, label: &str, limit: usize) -> AppResult<()> {
    if value.trim().is_empty() || value.len() > limit || value.contains(['\0', '\r', '\n']) {
        return Err(invalid(&format!("Enter a valid {label}")));
    }
    Ok(())
}

impl Config {
    pub(crate) fn validate(&self) -> AppResult<()> {
        check_text(&self.name, "MCP server name", 120)?;
        match self.transport {
            Transport::Stdio => {
                check_text(self.command.as_deref().unwrap_or_default(), "command", 1024)?;
                if self.args.len() > 32 {
                    return Err(invalid("An MCP server accepts at most 32 arguments"));
                }
                for argument in &self.args {
                    if argument.len() > 512 || argument.contains('\0') {
                        return Err(invalid("Invalid MCP process argument"));
                    }
                }
            }
            Transport::Http => {
                let url = self.url.as_deref().unwrap_or_default();
                let parsed = reqwest::Url::parse(url)
                    .map_err(|_| invalid("Enter a valid MCP server URL"))?;
                if url.len() > 2048
                    || !matches!(parsed.scheme(), "http" | "https")
                    || parsed.host_str().is_none()
                    || !parsed.username().is_empty()
                    || parsed.password().is_some()
                    || parsed.fragment().is_some()
                    || parsed.query().is_some()
                {
                    return Err(invalid("MCP URLs must use http or https"));
                }
            }
        }
        if self.allowed_tools.len() > 64 {
            return Err(invalid("Select at most 64 MCP tools"));
        }
        for name in &self.allowed_tools {
            check_text(name, "tool name", 128)?;
        }
        Ok(())
    }
}

enum Inner {
    Stdio(Box<StdioSession>),
    Http {
        client: reqwest::Client,
        url: String,
        token: Option<String>,
        headers: BTreeMap<String, String>,
        session: Option<String>,
        version: Option<String>,
    },
}

struct StdioSession {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    group: ProcessGroup,
}

pub(crate) struct Session {
    inner: Inner,
    next_id: u64,
    operation: Option<OwnedRwLockReadGuard<()>>,
}

impl Session {
    #[cfg(test)]
    pub(crate) async fn connect(config: &Config, token: Option<&str>) -> AppResult<Self> {
        Self::open(config, token, &BTreeMap::new(), &BTreeMap::new(), None).await
    }

    async fn open(
        config: &Config,
        token: Option<&str>,
        env: &BTreeMap<String, String>,
        headers: &BTreeMap<String, String>,
        operation: Option<OwnedRwLockReadGuard<()>>,
    ) -> AppResult<Self> {
        config.validate()?;
        let inner = match config.transport {
            Transport::Stdio => {
                let mut command = Command::new(config.command.as_deref().unwrap_or_default());
                command
                    .args(&config.args)
                    .envs(env)
                    .stdin(Stdio::piped())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::null())
                    .kill_on_drop(true);
                let (mut child, group) = process::spawn(command)
                    .map_err(|_| error("The MCP process could not be started"))?;
                let stdin = child
                    .stdin
                    .take()
                    .ok_or_else(|| error("The MCP process has no input"))?;
                let stdout = child
                    .stdout
                    .take()
                    .ok_or_else(|| error("The MCP process has no output"))?;
                Inner::Stdio(Box::new(StdioSession {
                    child,
                    stdin,
                    stdout: BufReader::new(stdout),
                    group,
                }))
            }
            Transport::Http => {
                let client = reqwest::Client::builder()
                    .timeout(REQUEST_TIMEOUT)
                    .no_proxy()
                    .redirect(reqwest::redirect::Policy::none())
                    .build()
                    .map_err(|_| error("The MCP HTTP client could not be created"))?;
                Inner::Http {
                    client,
                    url: config.url.clone().unwrap_or_default(),
                    token: token.map(str::to_owned),
                    headers: headers.clone(),
                    session: None,
                    version: None,
                }
            }
        };
        let mut session = Self {
            inner,
            next_id: 1,
            operation,
        };
        let initialized = session
            .request(
                "initialize",
                json!({
                    "protocolVersion": "2025-03-26",
                    "capabilities": {},
                    "clientInfo": { "name": "Toku", "version": env!("CARGO_PKG_VERSION") }
                }),
            )
            .await?;
        let version = initialized["protocolVersion"]
            .as_str()
            .filter(|version| {
                matches!(
                    *version,
                    "2024-11-05" | "2025-03-26" | "2025-06-18" | "2025-11-25"
                )
            })
            .ok_or_else(|| error("The MCP server negotiated an unsupported protocol version"))?;
        if let Inner::Http {
            version: current, ..
        } = &mut session.inner
        {
            *current = Some(version.into());
        }
        session
            .notify("notifications/initialized", json!({}))
            .await?;
        Ok(session)
    }

    pub(crate) async fn list(&mut self) -> AppResult<Vec<McpTool>> {
        let mut parsed = Vec::new();
        let mut params = json!({});
        for _ in 0..8 {
            let result = self.request("tools/list", params).await?;
            let tools = result["tools"]
                .as_array()
                .ok_or_else(|| error("The MCP server returned an invalid tool list"))?;
            for tool in tools {
                let Some(name) = tool["name"]
                    .as_str()
                    .filter(|name| check_text(name, "tool name", 128).is_ok())
                else {
                    continue;
                };
                let declared = &tool["inputSchema"];
                let schema = if declared.is_object()
                    && declared.get("type").map_or(true, |kind| kind == "object")
                {
                    declared.clone()
                } else {
                    json!({"type": "object", "properties": {}})
                };
                if schema.to_string().len() > 8192 {
                    continue;
                }
                if parsed.len() >= 256 {
                    return Err(error("The MCP tool list is too large"));
                }
                parsed.push(McpTool {
                    name: name.into(),
                    description: super::files::bound(
                        tool["description"].as_str().unwrap_or_default(),
                        1024,
                    )
                    .into(),
                    input_schema: schema.clone(),
                });
            }
            let Some(cursor) = result["nextCursor"]
                .as_str()
                .filter(|cursor| !cursor.is_empty() && cursor.len() <= 1024)
            else {
                return Ok(parsed);
            };
            params = json!({"cursor":cursor});
        }
        Err(error("The MCP server sent too many tool pages"))
    }

    pub(crate) async fn call(&mut self, name: &str, arguments: &Value) -> AppResult<Value> {
        if name.is_empty() || !arguments.is_object() {
            return Err(invalid(
                "A tool call needs a name and an object of arguments",
            ));
        }
        self.request(
            "tools/call",
            json!({ "name": name, "arguments": arguments }),
        )
        .await
    }

    async fn request(&mut self, method: &str, params: Value) -> AppResult<Value> {
        let id = self.next_id;
        self.next_id += 1;
        let request = json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params });
        match &mut self.inner {
            Inner::Stdio(session) => {
                let line = serde_json::to_vec(&request)
                    .map_err(|_| error("The MCP request could not be encoded"))?;
                tokio::time::timeout(REQUEST_TIMEOUT, async {
                    session.stdin.write_all(&line).await?;
                    session.stdin.write_all(b"\n").await?;
                    session.stdin.flush().await
                })
                .await
                .map_err(|_| error("The MCP process did not accept a request"))?
                .map_err(|_| error("The MCP process input is closed"))?;
                read_stdio(&mut session.stdout, id).await
            }
            Inner::Http {
                client,
                url,
                token,
                headers,
                session,
                version,
            } => {
                http_request(
                    client,
                    url,
                    token.as_deref(),
                    headers,
                    session,
                    version.as_deref(),
                    &request,
                )
                .await
            }
        }
    }

    async fn notify(&mut self, method: &str, params: Value) -> AppResult<()> {
        let request = json!({ "jsonrpc": "2.0", "method": method, "params": params });
        match &mut self.inner {
            Inner::Stdio(session) => {
                let line = serde_json::to_vec(&request)
                    .map_err(|_| error("The MCP notification could not be encoded"))?;
                tokio::time::timeout(REQUEST_TIMEOUT, async {
                    session.stdin.write_all(&line).await?;
                    session.stdin.write_all(b"\n").await?;
                    session.stdin.flush().await
                })
                .await
                .map_err(|_| error("The MCP process did not accept a notification"))?
                .map_err(|_| error("The MCP process input is closed"))?;
                Ok(())
            }
            Inner::Http {
                client,
                url,
                token,
                headers,
                session,
                version,
            } => http_request(
                client,
                url,
                token.as_deref(),
                headers,
                session,
                version.as_deref(),
                &request,
            )
            .await
            .map(|_| ()),
        }
    }

    pub(crate) async fn close(mut self) {
        if let Inner::Stdio(session) = &mut self.inner {
            let _ = session.group.kill();
            let _ = session.child.kill().await;
        } else if let Some(request) = self.http_delete_request() {
            let _ = request.send().await;
            if let Inner::Http { session, .. } = &mut self.inner {
                *session = None;
            }
        }
    }

    fn http_delete_request(&self) -> Option<reqwest::RequestBuilder> {
        let Inner::Http {
            client,
            url,
            token,
            headers,
            session: Some(session),
            version,
        } = &self.inner
        else {
            return None;
        };
        let mut request = client
            .delete(url.as_str())
            .timeout(Duration::from_secs(2))
            .header("mcp-session-id", session.as_str())
            .header(
                "mcp-protocol-version",
                version.as_deref().unwrap_or("2025-03-26"),
            );
        if let Some(token) = token {
            request = request.bearer_auth(token);
        }
        for (name, value) in headers {
            request = request.header(name.as_str(), value.as_str());
        }
        Some(request)
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        if let Inner::Stdio(session) = &mut self.inner {
            let _ = session.group.kill();
            let _ = session.child.start_kill();
        } else if let (Some(operation), Some(request), Ok(runtime)) = (
            self.operation.take(),
            self.http_delete_request(),
            tokio::runtime::Handle::try_current(),
        ) {
            // Cancellation drops the in-flight response. Keep shutdown waiting
            // on this session until the bounded DELETE finishes.
            runtime.spawn(async move {
                let _operation = operation;
                let _ = request.send().await;
            });
        }
    }
}

async fn read_stdio(stdout: &mut BufReader<ChildStdout>, id: u64) -> AppResult<Value> {
    let deadline = tokio::time::Instant::now() + REQUEST_TIMEOUT;
    let mut line = Vec::new();
    let mut total = 0;
    loop {
        line.clear();
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        if remaining.is_zero() {
            return Err(error("The MCP server did not answer in time"));
        }
        let read = tokio::time::timeout(
            remaining,
            stdout
                .take((BODY_LIMIT + 1 - total) as u64)
                .read_until(b'\n', &mut line),
        )
        .await
        .map_err(|_| error("The MCP server did not answer in time"))?
        .map_err(|_| error("The MCP server output is closed"))?;
        if read == 0 {
            return Err(error("The MCP server exited before answering"));
        }
        total += read;
        if total > BODY_LIMIT {
            return Err(error("The MCP server sent an oversized response"));
        }
        let Ok(value) = serde_json::from_slice::<Value>(&line) else {
            // Test harnesses and some servers print banners before protocol data.
            continue;
        };
        if value["id"].as_u64() != Some(id) {
            continue;
        }
        return response(value);
    }
}

fn response(value: Value) -> AppResult<Value> {
    if value["jsonrpc"] != "2.0" || value.get("error").is_some() {
        return Err(error("The MCP server reported a JSON-RPC error"));
    }
    value
        .get("result")
        .cloned()
        .ok_or_else(|| error("The MCP server response is missing its result"))
}

async fn http_request(
    client: &reqwest::Client,
    url: &str,
    token: Option<&str>,
    headers: &BTreeMap<String, String>,
    session: &mut Option<String>,
    version: Option<&str>,
    request: &Value,
) -> AppResult<Value> {
    let mut builder = client
        .post(url)
        .header(
            reqwest::header::ACCEPT,
            "application/json, text/event-stream",
        )
        .json(request);
    if let Some(token) = token.filter(|token| !token.is_empty()) {
        builder = builder.bearer_auth(token);
    }
    for (name, value) in headers {
        builder = builder.header(name, value);
    }
    if let Some(id) = session.as_deref() {
        builder = builder.header("mcp-session-id", id);
    }
    if let Some(version) = version {
        builder = builder.header("mcp-protocol-version", version);
    }
    let http_response = builder
        .send()
        .await
        .map_err(|_| error("The MCP server is unreachable"))?;
    if let Some(id) = http_response
        .headers()
        .get("mcp-session-id")
        .and_then(|value| value.to_str().ok())
    {
        *session = Some(id.into());
    }
    let status = http_response.status();
    if !status.is_success() {
        return Err(error(format!(
            "The MCP server returned HTTP {}",
            status.as_u16()
        )));
    }
    if request.get("id").is_none() {
        return Ok(Value::Null);
    }
    let content_type = http_response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
        .to_owned();
    let id = request["id"].as_u64().unwrap_or_default();
    let mut stream = http_response.bytes_stream();
    let mut bytes = 0;
    if content_type.contains("text/event-stream") {
        let mut sse = crate::chat::Sse::default();
        let mut found = None;
        let mut event = |data: &[u8]| {
            let value: Value =
                serde_json::from_slice(data).map_err(|_| error("Invalid MCP SSE event"))?;
            if value["id"].as_u64() == Some(id) {
                found = Some(response(value));
                return Ok(true);
            }
            Ok(false)
        };
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(|_| error("The MCP stream could not be read"))?;
            bytes += chunk.len();
            if bytes > BODY_LIMIT {
                return Err(error("The MCP server sent an oversized response"));
            }
            if sse.feed(&chunk, &mut event)? {
                return found.unwrap();
            }
        }
        if sse.finish(event)? {
            return found.unwrap();
        }
        return Err(error("The MCP stream ended before a response arrived"));
    }
    if !content_type.contains("application/json") {
        return Err(error("Unsupported MCP response content type"));
    }
    let mut body = Vec::new();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|_| error("The MCP response could not be read"))?;
        if body.len() + chunk.len() > BODY_LIMIT {
            return Err(error("The MCP server sent an oversized response"));
        }
        body.extend_from_slice(&chunk);
    }
    let value: Value =
        serde_json::from_slice(&body).map_err(|_| error("The MCP server returned invalid JSON"))?;
    if value["id"].as_u64() != Some(id) {
        return Err(error("The MCP server returned a mismatched response"));
    }
    response(value)
}
