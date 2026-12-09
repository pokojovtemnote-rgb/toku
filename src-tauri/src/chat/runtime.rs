use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use tokio::sync::{oneshot, Notify};
use tokio_util::sync::CancellationToken;

use super::protocol::{receive, Part, TargetEndpoint};
use super::tool_protocol::MAX_CALLS;
use super::{ChatEvent, ChatMessage, ChatRole, ChatStreamReq, ChatStreamResult, ChatTurn};
use crate::db::Db;
use crate::error::{AppError, AppResult};
use crate::providers::ProviderProtocol;
use crate::secrets::SecretStore;
use crate::tools::{dispatch::Dispatch, ToolState};
use serde_json::{json, Value};

const MAX_STEPS: usize = 10;

struct Job {
    token: CancellationToken,
    window: String,
}

type Jobs = Mutex<HashMap<String, Job>>;
type ApprovalKey = (String, String, String);
type Approvals = Mutex<HashMap<ApprovalKey, Pending>>;

struct Pending {
    terminal: bool,
    sender: oneshot::Sender<Decision>,
}

pub(crate) enum Decision {
    Approve(Option<String>),
    Reject,
}

#[derive(Default)]
pub(crate) struct ChatRuntime {
    jobs: Arc<Jobs>,
    approvals: Arc<Approvals>,
    idle: Arc<Notify>,
}

pub(crate) struct ActiveStream {
    jobs: Arc<Jobs>,
    approvals: Arc<Approvals>,
    idle: Arc<Notify>,
    pub(super) id: String,
    pub(crate) window: String,
    pub token: CancellationToken,
}

impl ChatRuntime {
    pub(crate) fn start(&self, id: &str, window: &str) -> AppResult<ActiveStream> {
        let mut jobs = self
            .jobs
            .lock()
            .map_err(|_| AppError::internal("Chat runtime lock is poisoned"))?;
        if !jobs.is_empty() {
            return Err(AppError::new(
                "chat_busy",
                "Another response is already streaming",
                true,
            ));
        }
        let token = CancellationToken::new();
        jobs.insert(
            id.into(),
            Job {
                token: token.clone(),
                window: window.into(),
            },
        );
        Ok(ActiveStream {
            id: id.into(),
            token,
            window: window.into(),
            jobs: Arc::clone(&self.jobs),
            approvals: Arc::clone(&self.approvals),
            idle: Arc::clone(&self.idle),
        })
    }

    /// Delivers a one-use decision to the exact window, stream and tool call
    /// that is waiting for it. A stale or replayed click is rejected.
    pub(crate) fn respond(
        &self,
        window: &str,
        stream: &str,
        call: &str,
        approve: bool,
        command: Option<String>,
    ) -> AppResult<()> {
        let jobs = self
            .jobs
            .lock()
            .map_err(|_| AppError::internal("Chat runtime lock is poisoned"))?;
        if !jobs
            .get(stream)
            .is_some_and(|job| job.window == window && !job.token.is_cancelled())
        {
            return Err(decision_error(
                "This stream is no longer active in this window",
            ));
        }
        let (sender, decision) = {
            let mut approvals = self
                .approvals
                .lock()
                .map_err(|_| AppError::internal("Approval registry lock is poisoned"))?;
            let key = (window.into(), stream.into(), call.into());
            let pending = approvals
                .get(&key)
                .ok_or_else(|| decision_error("This approval is no longer pending"))?;
            if approve && pending.terminal {
                crate::tools::terminal::validate(command.as_deref().ok_or_else(|| {
                    decision_error("A terminal approval must include the exact final command")
                })?)?;
            } else if command.is_some() {
                return Err(decision_error(
                    "Only a terminal approval can include a command",
                ));
            }
            let sender = approvals.remove(&key).unwrap().sender;
            let decision = if approve {
                Decision::Approve(command)
            } else {
                Decision::Reject
            };
            (sender, decision)
        };
        sender.send(decision).map_err(|_| {
            AppError::new(
                "tool_decision",
                "The tool call is no longer waiting for a decision",
                false,
            )
        })
    }

    fn cancel_approvals(&self, stream: &str) {
        if let Ok(mut approvals) = self.approvals.lock() {
            approvals.retain(|(_, pending, _), _| pending != stream);
        }
    }
    pub(crate) fn abort(&self, id: &str, window: &str) {
        if let Ok(jobs) = self.jobs.lock() {
            if let Some(job) = jobs.get(id).filter(|job| job.window == window) {
                job.token.cancel();
                self.cancel_approvals(id);
            }
        }
    }

    pub(crate) fn close_window(&self, window: &str) {
        if let Ok(jobs) = self.jobs.lock() {
            for (id, job) in jobs.iter().filter(|(_, job)| job.window == window) {
                job.token.cancel();
                self.cancel_approvals(id);
            }
        }
    }

    pub(crate) async fn shutdown(&self) {
        {
            let Ok(jobs) = self.jobs.lock() else { return };
            if jobs.is_empty() {
                return;
            }
            for (id, job) in jobs.iter() {
                job.token.cancel();
                self.cancel_approvals(id);
            }
        }
        let _ = tokio::time::timeout(std::time::Duration::from_secs(2), async {
            while self.jobs.lock().is_ok_and(|jobs| !jobs.is_empty()) {
                self.idle.notified().await;
            }
        })
        .await;
    }
}

fn decision_error(message: &str) -> AppError {
    AppError::new("tool_decision", message, false)
}

impl ActiveStream {
    fn pending(&self, call: &str, terminal: bool) -> AppResult<oneshot::Receiver<Decision>> {
        let (sender, receiver) = oneshot::channel();
        let mut approvals = self
            .approvals
            .lock()
            .map_err(|_| AppError::internal("Approval registry lock is poisoned"))?;
        let key = (self.window.clone(), self.id.clone(), call.into());
        if self.token.is_cancelled() || approvals.contains_key(&key) {
            return Err(AppError::internal("Duplicate tool approval"));
        }
        approvals.insert(key, Pending { terminal, sender });
        Ok(receiver)
    }

    fn cancel_pending(&self, call: &str) {
        if let Ok(mut approvals) = self.approvals.lock() {
            approvals.remove(&(self.window.clone(), self.id.clone(), call.into()));
        }
    }
    pub(crate) async fn wait_for_decision(
        &self,
        call: &str,
        terminal: bool,
        ask: impl FnOnce(),
    ) -> AppResult<Decision> {
        let receiver = self.pending(call, terminal)?;
        ask();
        tokio::select! {
            biased;
            _ = self.token.cancelled() => {
                self.cancel_pending(call);
                Ok(Decision::Reject)
            }
            decision = receiver => decision.map_err(|_| decision_error("The approval is no longer pending")),
        }
    }
}

impl Drop for ActiveStream {
    fn drop(&mut self) {
        self.token.cancel();
        if let Ok(mut jobs) = self.jobs.lock() {
            if let Ok(mut approvals) = self.approvals.lock() {
                approvals.retain(|(_, pending, _), _| pending != &self.id);
            }
            jobs.remove(&self.id);
            self.idle.notify_one();
        }
    }
}

#[derive(Default)]
pub(super) struct ThinkSplitter {
    depth: usize,
    pending: String,
}

impl ThinkSplitter {
    pub(super) fn feed(&mut self, text: &str, mut emit: impl FnMut(bool, &str)) {
        const OPEN: &str = "<think>";
        const CLOSE: &str = "</think>";
        self.pending.push_str(text);
        let mut remaining = self.pending.as_str();
        while let Some(index) = remaining.find('<') {
            if index > 0 {
                emit(self.depth > 0, &remaining[..index]);
            }
            remaining = &remaining[index..];
            if let Some(rest) = remaining.strip_prefix(OPEN) {
                self.depth += 1;
                remaining = rest;
            } else if let Some(rest) = remaining.strip_prefix(CLOSE) {
                self.depth = self.depth.saturating_sub(1);
                remaining = rest;
            } else if OPEN.starts_with(remaining) || CLOSE.starts_with(remaining) {
                break;
            } else {
                emit(self.depth > 0, "<");
                remaining = &remaining[1..];
            }
        }
        if !remaining.is_empty() && !OPEN.starts_with(remaining) && !CLOSE.starts_with(remaining) {
            emit(self.depth > 0, remaining);
            remaining = "";
        }
        let consumed = self.pending.len() - remaining.len();
        self.pending.drain(..consumed);
    }

    pub(super) fn flush(&mut self, emit: impl FnOnce(bool, &str)) {
        // A trailing literal '<' is useful in ordinary text, but a truncated
        // think tag must never show up in the assistant's answer.
        if self.pending == "<" {
            emit(self.depth > 0, &self.pending);
        }
        self.pending.clear();
    }
}

#[derive(Default)]
pub(super) struct Generation {
    first_token: Option<Instant>,
    chunks: i64,
    prompt: Option<i64>,
    completion: Option<i64>,
}

impl Generation {
    pub(super) fn append(
        &mut self,
        message: &mut ChatMessage,
        send: &impl Fn(ChatEvent),
        reasoning: bool,
        text: &str,
    ) {
        if text.is_empty() {
            return;
        }
        self.first_token.get_or_insert_with(Instant::now);
        if reasoning {
            message
                .reasoning
                .get_or_insert_with(String::new)
                .push_str(text);
            send(ChatEvent::Reasoning { delta: text.into() });
        } else {
            message.content.push_str(text);
            send(ChatEvent::Delta { delta: text.into() });
        }
    }

    pub(super) fn finalize(&self, message: &mut ChatMessage, start: Instant) {
        message.prompt_tokens = self.prompt;
        message.completion_tokens = self.completion;
        if let Some(first) = self.first_token {
            message.ttft_ms = Some(first.duration_since(start).as_millis() as i64);
            let seconds = first.elapsed().as_secs_f64().max(0.001);
            message.tok_per_sec = Some(self.completion.unwrap_or(self.chunks) as f64 / seconds);
        }
    }
}

enum Outcome {
    Completed,
    Aborted,
    Failed(AppError),
}

#[cfg(test)]
pub(super) async fn run_stream(
    db: &Db,
    req: ChatStreamReq,
    endpoint: TargetEndpoint,
    job: ActiveStream,
    emit: impl Fn(ChatEvent) -> bool,
) -> AppResult<ChatStreamResult> {
    run_stream_with_tools(
        db,
        req,
        endpoint,
        job,
        &ToolState::default(),
        &crate::secrets::MemorySecrets::default(),
        emit,
    )
    .await
}

pub(crate) async fn run_stream_with_tools(
    db: &Db,
    req: ChatStreamReq,
    endpoint: TargetEndpoint,
    job: ActiveStream,
    state: &ToolState,
    secrets: &dyn SecretStore,
    emit: impl Fn(ChatEvent) -> bool,
) -> AppResult<ChatStreamResult> {
    let token = job.token.clone();
    let send = |event| {
        if !emit(event) {
            token.cancel();
        }
    };
    let result = match Dispatch::new(db, state, secrets, req.tools.unwrap_or_default()) {
        Ok(dispatch) => run_generation(db, req, endpoint, &job, &dispatch, &send).await,
        Err(error) => Err(error),
    };
    drop(job);
    match result {
        Ok((result, usage, terminal)) => {
            if let Some(usage) = usage {
                send(usage);
            }
            send(terminal);
            Ok(result)
        }
        Err(error) => {
            send(ChatEvent::Error {
                code: error.code,
                message: error.message.clone(),
                retryable: error.retryable,
            });
            Err(error)
        }
    }
}

async fn run_generation(
    db: &Db,
    mut req: ChatStreamReq,
    endpoint: TargetEndpoint,
    job: &ActiveStream,
    dispatch: &Dispatch<'_>,
    send: &impl Fn(ChatEvent),
) -> AppResult<(ChatStreamResult, Option<ChatEvent>, ChatEvent)> {
    let skill_prompt = crate::skills::prompt_for(db, &req.skills)?;
    let mut body = endpoint.payload(&req)?;
    let token = &job.token;
    if let Some(definitions) = dispatch.definitions(endpoint.protocol) {
        body["tools"] = definitions;
    }
    let (result, user_message_id, mut message) =
        db.start_chat(req.conversation_id.as_deref(), &req.messages)?;
    if let Some(prompt) = skill_prompt {
        // The injected turn is wire-only: it is added after the visible history
        // has been persisted so it can never appear in the conversation.
        req.messages.insert(
            0,
            ChatTurn {
                role: ChatRole::System,
                content: prompt,
                reasoning: None,
                attachments: Vec::new(),
            },
        );
        body = endpoint.payload(&req)?;
        if let Some(definitions) = dispatch.definitions(endpoint.protocol) {
            body["tools"] = definitions;
        }
    }
    send(ChatEvent::Start {
        conversation_id: result.conversation_id.clone(),
        user_message_id,
        assistant_message_id: result.assistant_message_id.clone(),
    });

    let start = Instant::now();
    let mut generation = Generation::default();
    let stream = stream_steps(
        &endpoint,
        body,
        job,
        dispatch,
        &mut generation,
        &mut message,
        send,
    );
    let outcome = tokio::select! {
        biased;
        _ = token.cancelled() => Outcome::Aborted,
        result = stream => match result {
            _ if token.is_cancelled() => Outcome::Aborted,
            Ok(()) => Outcome::Completed,
            Err(error) => Outcome::Failed(error),
        },
    };
    generation.finalize(&mut message, start);
    message.model_label = Some(endpoint.model_label);
    message.provider_id = endpoint.provider_id;
    let conversation = db.finish_chat(&message)?;
    let ttft_ms = message.ttft_ms;
    let tok_per_sec = message.tok_per_sec;

    match outcome {
        Outcome::Completed => {
            let usage = ChatEvent::Usage {
                prompt_tokens: generation.prompt.unwrap_or(0),
                completion_tokens: generation.completion.unwrap_or(generation.chunks),
            };
            Ok((
                result,
                Some(usage),
                ChatEvent::Done {
                    message,
                    conversation,
                    ttft_ms: ttft_ms.unwrap_or(0),
                    tok_per_sec: tok_per_sec.unwrap_or(0.0),
                },
            ))
        }
        Outcome::Aborted => Ok((
            result,
            None,
            ChatEvent::Aborted {
                message,
                conversation,
                ttft_ms,
                tok_per_sec,
            },
        )),
        Outcome::Failed(error) => Err(error),
    }
}

async fn stream_steps(
    endpoint: &TargetEndpoint,
    mut body: Value,
    job: &ActiveStream,
    dispatch: &Dispatch<'_>,
    generation: &mut Generation,
    message: &mut ChatMessage,
    send: &impl Fn(ChatEvent),
) -> AppResult<()> {
    let token = &job.token;
    let mut total_calls = 0;
    for step in 1..=MAX_STEPS {
        let content_start = message.content.len();
        let reasoning_start = message.reasoning.as_ref().map_or(0, String::len);
        let mut splitter = ThinkSplitter::default();
        let (mut round_prompt, mut round_completion) = (None, None);
        let round = receive(endpoint, &body, token, |part| {
            if token.is_cancelled() {
                return;
            }
            match part {
                Part::Text(text) => {
                    generation.chunks += i64::from(!text.is_empty());
                    splitter.feed(text, |reasoning, delta| {
                        if !token.is_cancelled() {
                            generation.append(message, send, reasoning, delta);
                        }
                    });
                }
                Part::Reasoning(text) => {
                    generation.chunks += i64::from(!text.is_empty());
                    generation.append(message, send, true, text);
                }
                Part::Usage { prompt, completion } => {
                    round_prompt = prompt.or(round_prompt);
                    round_completion = completion.or(round_completion);
                }
            }
        })
        .await?;
        if token.is_cancelled() {
            return Ok(());
        }
        splitter.flush(|reasoning, delta| generation.append(message, send, reasoning, delta));
        if let Some(prompt) = round_prompt {
            generation.prompt = Some(generation.prompt.unwrap_or(0).saturating_add(prompt));
        }
        if let Some(completion) = round_completion {
            generation.completion = Some(
                generation
                    .completion
                    .unwrap_or(0)
                    .saturating_add(completion),
            );
        }
        let Some((assistant, calls)) = round.history(endpoint.protocol)? else {
            // Tool-turn text may be useful while the response streams, but
            // only the final answer belongs in the conversation history.
            message.content.drain(..content_start);
            if let Some(reasoning) = &mut message.reasoning {
                reasoning.drain(..reasoning_start);
                if reasoning.is_empty() {
                    message.reasoning = None;
                }
            }
            return Ok(());
        };
        total_calls += calls.len();
        if total_calls > MAX_CALLS || step == MAX_STEPS {
            return Err(AppError::new(
                "tool_limit",
                "This response reached its tool step or call limit",
                false,
            ));
        }
        let messages = body["messages"]
            .as_array_mut()
            .expect("chat payload has messages");
        messages.push(assistant);
        let mut anthropic = Vec::new();
        for call in calls {
            if token.is_cancelled() {
                return Ok(());
            }
            // Provider IDs are used only on the provider wire. IPC IDs are newly
            // generated so repeated or malicious provider IDs cannot replay approval.
            let call_id = uuid::Uuid::new_v4().to_string();
            send(ChatEvent::ToolCall {
                stream_id: job.id.clone(),
                call_id: call_id.clone(),
                name: call.name.clone(),
                arguments: call.arguments.clone().unwrap_or(Value::Null),
            });
            let started = Instant::now();
            let mut approval_value: Option<Value> = None;
            let executed = dispatch
                .execute(
                    &call.name,
                    call.arguments.as_ref(),
                    job,
                    &call_id,
                    |approval| {
                        if let Ok(value) = serde_json::to_value(&approval) {
                            approval_value = Some(value);
                        }
                        send(ChatEvent::ToolApprovalRequired {
                            stream_id: job.id.clone(),
                            call_id: call_id.clone(),
                            name: call.name.clone(),
                            approval,
                        });
                    },
                )
                .await;
            let (status, mut result) = match executed {
                _ if token.is_cancelled() => {
                    ("cancelled", json!({"message":"Tool call cancelled"}))
                }
                Ok(Some(result)) => ("success", result),
                Ok(None) => (
                    "rejected",
                    json!({"message":"The user rejected this tool call"}),
                ),
                Err(error) => ("error", json!({"code":error.code,"message":error.message})),
            };
            const RESULT_LIMIT: usize = 16 * 1024;
            let display = result.as_object_mut().and_then(|object| {
                let has_images = object
                    .get("images")
                    .and_then(Value::as_array)
                    .is_some_and(|images| !images.is_empty());
                if has_images {
                    object
                        .remove("images")
                        .map(|images| json!({"images": images}))
                } else {
                    None
                }
            });
            if result.to_string().len() > RESULT_LIMIT {
                let text = result.to_string();
                result = json!({
                    "truncated": true,
                    "message": "The tool result was truncated to fit the context window",
                    "preview": crate::tools::files::bound(&text, 12 * 1024),
                });
            }
            let duration_ms = started.elapsed().as_millis() as u64;
            let persisted_display = display
                .as_ref()
                .filter(|value| value.to_string().len() <= 512 * 1024);
            let record = json!({
                "callId": &call_id,
                "name": &call.name,
                "arguments": &call.arguments,
                "status": status,
                "result": &result,
                "display": persisted_display,
                "durationMs": duration_ms,
                "approval": &approval_value,
            });
            if let Some(array) = message
                .tool_steps
                .get_or_insert_with(|| json!([]))
                .as_array_mut()
            {
                array.push(record);
            }
            let content = json!({"status":status,"result":result}).to_string();
            send(ChatEvent::ToolResult {
                stream_id: job.id.clone(),
                call_id,
                name: call.name,
                result,
                display,
                status,
                duration_ms,
            });
            match endpoint.protocol {
                ProviderProtocol::Openai => messages.push(json!({"role":"tool","tool_call_id":call.id,"content":content})),
                ProviderProtocol::Anthropic => anthropic.push(json!({
                    "type":"tool_result","tool_use_id":call.id,"content":content,"is_error":status != "success",
                })),
            }
        }
        if !anthropic.is_empty() {
            messages.push(json!({"role":"user","content":anthropic}));
        }
        // Keep definitions available for interpreting history, but require a
        // text-only continuation once the budget for further calls is exhausted.
        if step + 1 == MAX_STEPS || total_calls == MAX_CALLS {
            body["tool_choice"] = if endpoint.protocol == ProviderProtocol::Anthropic {
                json!({"type":"none"})
            } else {
                json!("none")
            };
        }
    }
    Ok(())
}
