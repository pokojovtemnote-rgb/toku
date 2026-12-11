use std::collections::BTreeMap;
use std::path::Path;

use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use super::{files::Workspace, mcp, terminal, web, Approval, Toggles, ToolState};
use crate::chat::{ActiveStream, Decision};
use crate::db::Db;
use crate::error::{AppError, AppResult};
use crate::providers::ProviderProtocol;
use crate::secrets::SecretStore;

pub(crate) struct Dispatch<'a> {
    db: &'a Db,
    state: &'a ToolState,
    secrets: &'a dyn SecretStore,
    workspace: Option<String>,
    search_base: Option<String>,
    web_images: bool,
    tools: BTreeMap<String, Definition>,
}

struct Definition {
    description: String,
    schema: Value,
    remote: Option<(String, i64, String)>,
}

const STRING: &str = "string";
const INTEGER: &str = "integer";

impl<'a> Dispatch<'a> {
    pub(crate) fn new(
        db: &'a Db,
        state: &'a ToolState,
        secrets: &'a dyn SecretStore,
        toggles: Toggles,
    ) -> AppResult<Self> {
        let mut dispatch = Self {
            db,
            state,
            secrets,
            workspace: if toggles.files || toggles.terminal {
                db.tool_setting("workspace")?
            } else {
                None
            },
            search_base: if toggles.web {
                db.tool_setting("searxng")?
            } else {
                None
            },
            web_images: if toggles.web {
                db.load_settings()?.web_images
            } else {
                false
            },
            tools: BTreeMap::new(),
        };
        if toggles.files {
            dispatch.add(
                "fs_list",
                "List files and folders in a relative workspace directory ('.' for root).",
                &[("path", STRING)],
                &[],
            );
            dispatch.add("fs_read", "Read UTF-8 lines in a workspace file, using inclusive one-based startLine and endLine.", &[("path", STRING), ("startLine", INTEGER), ("endLine", INTEGER)], &["path"]);
            dispatch.add(
                "fs_search",
                "Find literal text in a UTF-8 workspace file.",
                &[("path", STRING), ("query", STRING)],
                &["path", "query"],
            );
            dispatch.add("fs_propose_edit", "Propose replacement UTF-8 content for an existing workspace file. Waits for user approval.", &[("path", STRING), ("content", STRING)], &["path", "content"]);
            dispatch.add(
                "fs_write",
                "Create a new text file inside the workspace with the given path and content. Fails if the file already exists.",
                &[("path", STRING), ("content", STRING)],
                &["path", "content"],
            );
        }
        if toggles.terminal {
            dispatch.add("terminal_run", "Propose one shell command for the user to review. The shell runs on the host from the workspace only after approval.", &[("command", STRING)], &["command"]);
        }
        if toggles.web {
            dispatch.add(
                "web_search",
                "Search the public web and return result snippets.",
                &[("query", STRING)],
                &["query"],
            );
            dispatch.add(
                "web_fetch",
                "Read text from a public HTTP or HTTPS page.",
                &[("url", STRING)],
                &["url"],
            );
        }
        if toggles.mcp {
            let mut count = 0;
            for record in db
                .mcp_records()?
                .into_iter()
                .filter(|record| record.config.enabled)
            {
                for tool in &record.tools {
                    if !record.config.allowed_tools.contains(&tool.name) {
                        continue;
                    }
                    if count >= 64 {
                        return Ok(dispatch);
                    }
                    let hash = Sha256::digest(format!("{}:{}", record.config.id, tool.name));
                    let name: String = tool
                        .name
                        .chars()
                        .take(32)
                        .map(|character| {
                            if character.is_ascii_alphanumeric() || character == '_' {
                                character
                            } else {
                                '_'
                            }
                        })
                        .collect();
                    let alias = format!(
                        "mcp_{name}_{:x}",
                        u64::from_be_bytes(hash[..8].try_into().unwrap())
                    );
                    dispatch.tools.insert(
                        alias,
                        Definition {
                            description: format!(
                                "{} · {}: {}",
                                record.config.name, tool.name, tool.description
                            ),
                            schema: tool.input_schema.clone(),
                            remote: Some((
                                record.config.id.clone(),
                                record.revision,
                                tool.name.clone(),
                            )),
                        },
                    );
                    count += 1;
                }
            }
        }
        Ok(dispatch)
    }

    fn add(
        &mut self,
        name: &str,
        description: &str,
        properties: &[(&str, &str)],
        required: &[&str],
    ) {
        let properties: serde_json::Map<String, Value> = properties
            .iter()
            .map(|(name, kind)| ((*name).into(), json!({"type":kind})))
            .collect();
        self.tools.insert(name.into(), Definition {
            description: description.into(),
            schema: json!({"type":"object","properties":properties,"required":required,"additionalProperties":false}),
            remote: None,
        });
    }

    pub(crate) fn definitions(&self, protocol: ProviderProtocol) -> Option<Value> {
        (!self.tools.is_empty()).then(|| Value::Array(self.tools.iter().map(|(name, definition)| {
            let Definition { description, schema, .. } = definition;
            match protocol {
                ProviderProtocol::Openai => json!({"type":"function","function":{"name":name,"description":description,"parameters":schema}}),
                ProviderProtocol::Anthropic => json!({"name":name,"description":description,"input_schema":schema}),
            }
        }).collect()))
    }

    pub(crate) async fn execute(
        &self,
        name: &str,
        args: Option<&Value>,
        job: &ActiveStream,
        call: &str,
        ask: impl FnOnce(Approval),
    ) -> AppResult<Option<Value>> {
        let definition = self
            .tools
            .get(name)
            .ok_or_else(|| error("This tool is not enabled"))?;
        let args = args.ok_or_else(|| error("Tool arguments must be a JSON object"))?;
        if job.token.is_cancelled() {
            return Ok(None);
        }
        if let Some((id, revision, tool)) = &definition.remote {
            let record = self.mcp_record(id, *revision, tool)?;
            let decision = job
                .wait_for_decision(call, false, || {
                    ask(Approval::Mcp {
                        server: record.config.name,
                        tool: tool.clone(),
                    })
                })
                .await?;
            if !matches!(decision, Decision::Approve(None)) || job.token.is_cancelled() {
                return Ok(None);
            }
            let (record, token) = {
                let _guard = self.state.lock_mcp()?;
                let record = self.mcp_record(id, *revision, tool)?;
                let token = if record.config.transport == mcp::Transport::Http {
                    self.secrets.get(&record.secret_account())?
                } else {
                    None
                };
                (record, token)
            };
            let result = self
                .state
                .run_mcp(|operation| async {
                    let mut session = record.connect(token.as_deref(), operation).await?;
                    let result = async {
                        let found = session.list().await?.into_iter().any(|entry| {
                            entry.name == *tool && entry.input_schema == definition.schema
                        });
                        if !found {
                            return Err(error(
                                "The allowed MCP tool changed or is no longer available",
                            ));
                        }
                        self.mcp_record(id, *revision, tool)?;
                        if job.token.is_cancelled() {
                            return Ok(None);
                        }
                        session.call(tool, args).await.map(Some)
                    }
                    .await;
                    session.close().await;
                    result
                })
                .await?;
            let Some(result) = result else {
                return Ok(None);
            };
            if result["isError"] == true {
                let text = result["content"]
                    .as_array()
                    .map(|items| {
                        items
                            .iter()
                            .filter_map(|item| item["text"].as_str())
                            .collect::<Vec<_>>()
                            .join("\n")
                    })
                    .filter(|text| !text.trim().is_empty())
                    .unwrap_or_else(|| "The MCP tool reported an error".into());
                return Err(AppError::new(
                    "mcp_tool_error",
                    super::files::bound(&text, 4096),
                    true,
                ));
            }
            return Ok(Some(result));
        }
        let value = match name {
            "fs_list" => self
                .workspace()?
                .list(args["path"].as_str().unwrap_or("."))?,
            "fs_read" => {
                let start = line(args, "startLine")?.unwrap_or(1);
                let end = line(args, "endLine")?.unwrap_or(start.saturating_add(199));
                self.workspace()?.read(string(args, "path")?, start, end)?
            }
            "fs_search" => self
                .workspace()?
                .search(string(args, "path")?, string(args, "query")?)?,
            "fs_propose_edit" => {
                let workspace = self.workspace()?;
                let edit = workspace.propose(string(args, "path")?, string(args, "content")?)?;
                let decision = job
                    .wait_for_decision(call, false, || {
                        ask(Approval::Edit {
                            edit_id: edit.id.clone(),
                            path: edit.path.clone(),
                            diff: edit.diff.clone(),
                        })
                    })
                    .await?;
                if !matches!(decision, Decision::Approve(None)) || job.token.is_cancelled() {
                    return Ok(None);
                }
                let path = self.workspace_path()?;
                let result = json!({"editId":edit.id,"path":edit.path});
                self.state.apply(path, workspace, edit)?;
                result
            }
            "fs_write" => {
                let workspace = self.workspace()?;
                let edit = workspace.create(string(args, "path")?, string(args, "content")?)?;
                let decision = job
                    .wait_for_decision(call, false, || {
                        ask(Approval::Edit {
                            edit_id: edit.id.clone(),
                            path: edit.path.clone(),
                            diff: edit.diff.clone(),
                        })
                    })
                    .await?;
                if !matches!(decision, Decision::Approve(None)) || job.token.is_cancelled() {
                    return Ok(None);
                }
                let path = self.workspace_path()?;
                let result =
                    json!({"editId":edit.id,"path":edit.path,"created":true,"diff":edit.diff});
                self.state.apply(path, workspace, edit)?;
                result
            }
            "terminal_run" => {
                let proposal =
                    terminal::Proposal::new(self.workspace_path()?, string(args, "command")?)?;
                let result = proposal
                    .execute(job, call, |proposal| {
                        ask(Approval::Terminal {
                            command: proposal.command().into(),
                            cwd: proposal.cwd(),
                            danger: proposal.is_dangerous(),
                            unconfined: true,
                        })
                    })
                    .await?;
                let Some(result) = result else {
                    return Ok(None);
                };
                serialize(result)?
            }
            "web_search" => {
                web::search(
                    string(args, "query")?,
                    self.search_base.as_deref(),
                    self.web_images,
                )
                .await?
            }
            "web_fetch" => serialize(web::fetch(string(args, "url")?).await?)?,
            _ => return Err(error("Unknown tool")),
        };
        Ok(Some(value))
    }

    fn mcp_record(&self, id: &str, revision: i64, tool: &str) -> AppResult<mcp::Record> {
        self.db
            .mcp_records()?
            .into_iter()
            .find(|record| {
                record.config.enabled
                    && record.config.id == id
                    && record.revision == revision
                    && record
                        .config
                        .allowed_tools
                        .iter()
                        .any(|allowed| allowed == tool)
            })
            .ok_or_else(|| error("This MCP server or its allowlist changed"))
    }

    fn workspace_path(&self) -> AppResult<&Path> {
        let path = self
            .workspace
            .as_deref()
            .ok_or_else(|| error("Select a workspace folder first"))?;
        if self.db.tool_setting("workspace")?.as_deref() != Some(path) {
            return Err(error("The workspace changed during this response"));
        }
        Ok(Path::new(path))
    }

    fn workspace(&self) -> AppResult<Workspace> {
        Workspace::open(self.workspace_path()?)
    }
}

fn error(message: &str) -> AppError {
    AppError::new("tool_error", message, false)
}

fn serialize(value: impl serde::Serialize) -> AppResult<Value> {
    serde_json::to_value(value).map_err(|_| error("Could not encode tool result"))
}

fn string<'a>(args: &'a Value, field: &str) -> AppResult<&'a str> {
    args[field]
        .as_str()
        .ok_or_else(|| error(&format!("'{field}' must be a string")))
}

fn line(args: &Value, field: &str) -> AppResult<Option<usize>> {
    args.get(field)
        .map(|value| {
            value
                .as_u64()
                .and_then(|line| usize::try_from(line).ok())
                .ok_or_else(|| error(&format!("'{field}' must be a positive line number")))
        })
        .transpose()
}
