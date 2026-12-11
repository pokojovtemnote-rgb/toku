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

const LOOP_PATTERN_MAX: usize = 16;
const LOOP_REPEAT_CHARS: usize = 120;

/// A model that gets stuck repeats a short cycle at the tail of its output.
/// Require at least 120 repeated characters so ordinary prose is not cut off.
pub(super) fn has_output_loop(text: &str) -> bool {
    let mut tail: Vec<char> = text.chars().rev().take(LOOP_REPEAT_CHARS).collect();
    if tail.len() < LOOP_REPEAT_CHARS {
        return false;
    }
    tail.reverse();
    (1..=LOOP_PATTERN_MAX)
        .any(|period| (period..LOOP_REPEAT_CHARS).all(|index| tail[index] == tail[index - period]))
}

fn output_loop_error() -> AppError {
    AppError::new(
        "output_loop",
        "Generation stopped: the model started repeating itself.",
        false,
    )
}

#[derive(Default)]
pub(super) struct Generation {
    first_token: Option<Instant>,
    chunks: i64,
    prompt: Option<i64>,
    completion: Option<i64>,
    loop_detected: bool,
}

impl Generation {
    /// Returns true once a repetition loop has been detected.
    pub(super) fn append(
        &mut self,
        message: &mut ChatMessage,
        send: &impl Fn(ChatEvent),
        reasoning: bool,
        text: &str,
    ) -> bool {
        if text.is_empty() {
            return self.loop_detected;
        }
        self.first_token.get_or_insert_with(Instant::now);
        if reasoning {
            let reasoning_text = message.reasoning.get_or_insert_with(String::new);
            reasoning_text.push_str(text);
            send(ChatEvent::Reasoning { delta: text.into() });
            if has_output_loop(reasoning_text) {
                self.loop_detected = true;
            }
        } else {
            message.content.push_str(text);
            send(ChatEvent::Delta { delta: text.into() });
            if has_output_loop(&message.content) {
                self.loop_detected = true;
            }
        }
        self.loop_detected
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

const WEB_INSTRUCTION_EN: &str = "When the user asks you to find or search for current facts, weather, photos, prices, or links, call the web_search tool first. Never invent URLs or sources: use only the results returned by web_search and web_fetch.";
const WEB_INSTRUCTION_RU: &str = "Если пользователь просит найти или поискать актуальные факты, погоду, фотографии, цены или ссылки, сначала вызови инструмент web_search. Никогда не выдумывай URL и источники: используй только результаты web_search и web_fetch.";

fn last_user(messages: &[ChatTurn]) -> Option<&ChatTurn> {
    messages
        .iter()
        .rev()
        .find(|turn| turn.role == ChatRole::User)
}

fn contains_cyrillic(text: &str) -> bool {
    text.chars()
        .any(|character| matches!(character, '\u{0400}'..='\u{04FF}'))
}

pub(super) fn web_instruction(messages: &[ChatTurn]) -> &'static str {
    if last_user(messages).is_some_and(|turn| contains_cyrillic(&turn.content)) {
        WEB_INSTRUCTION_RU
    } else {
        WEB_INSTRUCTION_EN
    }
}

pub(super) fn wants_web_search(text: &str) -> bool {
    const CYRILLIC: &[&str] = &[
        "найд",
        "найт",
        "погугл",
        "погод",
        "фото",
        "курс",
        "поищ",
        "поиск",
        "ссылк",
    ];
    const ENGLISH: &[&str] = &["find", "search", "google", "weather", "price", "prices"];
    text.to_lowercase()
        .split(|character: char| !character.is_alphanumeric())
        .any(|word| {
            CYRILLIC.iter().any(|stem| word.starts_with(stem))
                || (word.starts_with("цен") && !word.starts_with("цент"))
                || ENGLISH.contains(&word)
        })
}

fn has_web_tool(body: &Value) -> bool {
    body["tools"].as_array().is_some_and(|tools| {
        tools
            .iter()
            .any(|tool| tool["function"]["name"] == "web_search" || tool["name"] == "web_search")
    })
}

const WORKSPACE_INSTRUCTION_EN: &str = "Workspace status: the workspace folder \"{name}\" is connected. You can list, read, create, and edit files inside it and run terminal commands (each command requires user approval).\n\nHard rule: it is FORBIDDEN to claim that a file was created or saved, that a command was executed, or that something works in a \"virtual environment\" unless you actually called the corresponding tool. Never invent file paths.\n\nAvailable tools: fs_write (create a new file with a path and content), fs_propose_edit (edit an existing file), fs_read, fs_list, fs_search, terminal_run.";
const WORKSPACE_INSTRUCTION_RU: &str = "Статус рабочей папки: папка \"{name}\" подключена. Ты можешь просматривать, читать, создавать и редактировать файлы внутри неё и выполнять команды терминала (каждая команда требует подтверждения пользователя).\n\nЖёсткое правило: ЗАПРЕЩЕНО утверждать, что файл создан или сохранён, что команда выполнена, или что что-то работает в «виртуальной среде», если соответствующий инструмент не был вызван. Никогда не выдумывай пути к файлам.\n\nДоступные инструменты: fs_write (создать новый файл с путём и содержимым), fs_propose_edit (редактировать существующий файл), fs_read, fs_list, fs_search, terminal_run.";
const TOOLS_UNAVAILABLE_NOTE: &str = "Tools are unavailable for this model. Answer in plain text and do not claim that tools were used, files were created, or commands were executed.";

fn workspace_name(workspace: &str) -> &str {
    let trimmed = workspace.trim_end_matches(['/', '\\']);
    std::path::Path::new(trimmed)
        .file_name()
        .and_then(|name| name.to_str())
        .filter(|name| !name.is_empty())
        .unwrap_or(workspace)
}

fn workspace_instruction(workspace: &str, messages: &[ChatTurn]) -> String {
    let russian = last_user(messages).is_some_and(|turn| contains_cyrillic(&turn.content));
    let template = if russian {
        WORKSPACE_INSTRUCTION_RU
    } else {
        WORKSPACE_INSTRUCTION_EN
    };
    let environment = if cfg!(windows) {
        "Windows (cmd / PowerShell)"
    } else if cfg!(target_os = "macos") {
        "macOS (zsh)"
    } else {
        "Linux (bash)"
    };
    let instruction = template.replace("{name}", workspace_name(workspace));
    if russian {
        format!(
            "{instruction}\n\nОкружение: ОС: {environment}. Используй команды для этой оболочки."
        )
    } else {
        format!("{instruction}\n\nEnvironment: OS: {environment}. Use commands for this shell.")
    }
}

pub(super) fn wants_workspace_action(text: &str) -> bool {
    const CYRILLIC: &[&str] = &["созда", "запиш", "сохран", "выполн", "запуст", "сдела"];
    const ENGLISH: &[&str] = &["create", "write", "save", "run", "execute"];
    text.to_lowercase()
        .split(|character: char| !character.is_alphanumeric())
        .any(|word| {
            CYRILLIC.iter().any(|stem| word.starts_with(stem))
                || ENGLISH.iter().any(|stem| word.starts_with(stem))
        })
}

pub(super) fn claims_workspace_success(text: &str) -> bool {
    const MARKERS: &[&str] = &[
        "файл создан",
        "создан",
        "сохранён",
        "сохранен",
        "команда выполнена",
        "virtual environment",
        "виртуальной среде",
        "i created",
        "file created",
        "command executed",
    ];
    let text = text.to_lowercase();
    MARKERS.iter().any(|marker| text.contains(marker))
        || (text.contains("echo") && text.contains('>'))
}

fn has_tools(body: &Value) -> bool {
    body["tools"]
        .as_array()
        .is_some_and(|tools| !tools.is_empty())
}

fn template_parser_error(error: &AppError) -> bool {
    if error.code != "provider_response" || !error.message.starts_with("HTTP 400") {
        return false;
    }
    let message = error.message.to_lowercase();
    [
        "unable to generate parser for this template",
        "chat template",
        "jinja",
    ]
    .iter()
    .any(|marker| message.contains(marker))
}

fn without_tools(mut body: Value) -> Value {
    if let Some(object) = body.as_object_mut() {
        object.remove("tools");
        object.remove("tool_choice");
        if let Some(messages) = object.get_mut("messages").and_then(Value::as_array_mut) {
            messages.insert(0, json!({"role":"system","content":TOOLS_UNAVAILABLE_NOTE}));
        }
    }
    body
}

fn empty_failure(message: &ChatMessage) -> bool {
    message.content.is_empty()
        && message.reasoning.as_deref().map_or(true, str::is_empty)
        && message
            .tool_steps
            .as_ref()
            .and_then(Value::as_array)
            .map_or(true, Vec::is_empty)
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
    let visible_messages = req.messages.clone();
    let tools = req.tools.unwrap_or_default();
    let allow_workspace_retry = endpoint.provider_id.is_none()
        && (tools.files || tools.terminal)
        && last_user(&req.messages).is_some_and(|turn| wants_workspace_action(&turn.content));
    let mut injected = 0;
    if tools.files || tools.terminal {
        if let Some(workspace) = db.tool_setting("workspace")? {
            let instruction = workspace_instruction(&workspace, &req.messages);
            req.messages.insert(
                injected,
                ChatTurn {
                    role: ChatRole::System,
                    content: instruction,
                    reasoning: None,
                    attachments: Vec::new(),
                },
            );
            injected += 1;
        }
    }
    if tools.web {
        let instruction = web_instruction(&req.messages);
        req.messages.insert(
            injected,
            ChatTurn {
                role: ChatRole::System,
                content: instruction.into(),
                reasoning: None,
                attachments: Vec::new(),
            },
        );
        injected += 1;
    }
    if let Some(prompt) = skill_prompt {
        // Injected turns are wire-only: they are added after the visible
        // history has been persisted so they can never appear in the conversation.
        req.messages.insert(
            injected,
            ChatTurn {
                role: ChatRole::System,
                content: prompt,
                reasoning: None,
                attachments: Vec::new(),
            },
        );
        injected += 1;
    }
    if injected > 0 {
        body = endpoint.payload(&req)?;
        if let Some(definitions) = dispatch.definitions(endpoint.protocol) {
            body["tools"] = definitions;
        }
    }
    let (result, user_message_id, mut message) =
        db.start_chat(req.conversation_id.as_deref(), &visible_messages)?;
    let allow_web_retry = req.tools.is_some_and(|tools| tools.web)
        && endpoint.provider_id.is_none()
        && last_user(&req.messages).is_some_and(|turn| wants_web_search(&turn.content));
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
        allow_web_retry,
        allow_workspace_retry,
        &mut generation,
        &mut message,
        send,
    );
    // Cancelling the token drops the losing `stream` future, which owns the
    // reqwest response body, so the HTTP connection to the model closes here.
    let outcome = tokio::select! {
        biased;
        _ = token.cancelled() => {
            if generation.loop_detected {
                Outcome::Failed(output_loop_error())
            } else {
                Outcome::Aborted
            }
        }
        result = stream => match result {
            _ if generation.loop_detected => Outcome::Failed(output_loop_error()),
            _ if token.is_cancelled() => Outcome::Aborted,
            Ok(()) => Outcome::Completed,
            Err(error) => Outcome::Failed(error),
        },
    };
    generation.finalize(&mut message, start);
    message.model_label = Some(endpoint.model_label);
    message.provider_id = endpoint.provider_id;
    let outcome = match outcome {
        Outcome::Failed(error) => {
            if empty_failure(&message) {
                db.delete_message(&message.id)?;
            } else {
                db.finish_chat(&message)?;
            }
            return Err(error);
        }
        outcome => outcome,
    };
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
        Outcome::Failed(_) => unreachable!("failed outcomes return early"),
    }
}

fn reset_output(message: &mut ChatMessage, content_start: usize, reasoning_start: usize) {
    message.content.drain(..content_start);
    if let Some(reasoning) = &mut message.reasoning {
        reasoning.drain(..reasoning_start);
        if reasoning.is_empty() {
            message.reasoning = None;
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn stream_steps(
    endpoint: &TargetEndpoint,
    mut body: Value,
    job: &ActiveStream,
    dispatch: &Dispatch<'_>,
    allow_web_retry: bool,
    allow_workspace_retry: bool,
    generation: &mut Generation,
    message: &mut ChatMessage,
    send: &impl Fn(ChatEvent),
) -> AppResult<()> {
    let token = &job.token;
    let mut total_calls = 0;
    let mut forced_web = false;
    let mut forced_workspace = false;
    let mut template_retried = false;
    let mut template_error: Option<AppError> = None;
    for step in 1..=MAX_STEPS {
        let content_start = message.content.len();
        let reasoning_start = message.reasoning.as_ref().map_or(0, String::len);
        let mut splitter = ThinkSplitter::default();
        let (mut round_prompt, mut round_completion) = (None, None);
        let round = match receive(endpoint, &body, token, |part| {
            if token.is_cancelled() {
                return;
            }
            match part {
                Part::Text(text) => {
                    generation.chunks += i64::from(!text.is_empty());
                    splitter.feed(text, |reasoning, delta| {
                        if !token.is_cancelled()
                            && generation.append(message, send, reasoning, delta)
                        {
                            token.cancel();
                        }
                    });
                }
                Part::Reasoning(text) => {
                    generation.chunks += i64::from(!text.is_empty());
                    if generation.append(message, send, true, text) {
                        token.cancel();
                    }
                }
                Part::Usage { prompt, completion } => {
                    round_prompt = prompt.or(round_prompt);
                    round_completion = completion.or(round_completion);
                }
            }
        })
        .await
        {
            Ok(round) => {
                template_error = None;
                round
            }
            Err(error) => {
                if !template_retried
                    && endpoint.provider_id.is_none()
                    && has_tools(&body)
                    && template_parser_error(&error)
                {
                    // Some local chat templates cannot express tool calls.
                    // Answer once without tools instead of failing the chat.
                    template_retried = true;
                    template_error = Some(error);
                    body = without_tools(body);
                    continue;
                }
                // If the tool-free retry also failed, surface the original
                // template error instead of masking it with the retry result.
                return Err(template_error.take().unwrap_or(error));
            }
        };
        if forced_web || forced_workspace {
            // The forced choice applies to this request only; later turns must
            // be free to answer normally after the tool result.
            forced_web = false;
            forced_workspace = false;
            if let Some(object) = body.as_object_mut() {
                object.remove("tool_choice");
            }
        }
        if token.is_cancelled() {
            return Ok(());
        }
        splitter.flush(|reasoning, delta| {
            generation.append(message, send, reasoning, delta);
        });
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
            if step == 1 && allow_workspace_retry && claims_workspace_success(&message.content) {
                // A local model claimed success without calling a tool.
                // Discard the false claim and force exactly one tool attempt.
                reset_output(message, content_start, reasoning_start);
                body["tool_choice"] = if endpoint.protocol == ProviderProtocol::Anthropic {
                    json!({"type":"any"})
                } else {
                    json!("required")
                };
                forced_workspace = true;
                continue;
            }
            if step == 1 && allow_web_retry && has_web_tool(&body) {
                // A local model answered a clear search request from memory.
                // Discard that prose and give it one chance to use the web.
                reset_output(message, content_start, reasoning_start);
                body["tool_choice"] = json!({"type":"function","function":{"name":"web_search"}});
                forced_web = true;
                continue;
            }
            // Tool-turn text may be useful while the response streams, but
            // only the final answer belongs in the conversation history.
            reset_output(message, content_start, reasoning_start);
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

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::sync::mpsc;
    use std::time::Duration;

    use serde_json::json;
    use tiny_http::{Request, Response, Server};

    use super::*;
    use crate::chat::ModelTarget;
    use crate::tools::Toggles;

    fn endpoint(base_url: String, local: bool) -> TargetEndpoint {
        TargetEndpoint {
            base_url,
            protocol: ProviderProtocol::Openai,
            preset: if local {
                String::new()
            } else {
                "custom".into()
            },
            key: Some("example-key".into()),
            model: "model".into(),
            model_label: "Model".into(),
            provider_id: (!local).then(|| "provider".into()),
            local_context: local.then_some(4096),
            supports_vision: false,
        }
    }

    fn request(web: bool, content: &str) -> ChatStreamReq {
        request_with_tools(
            content,
            web.then(|| Toggles {
                web: true,
                ..Default::default()
            }),
        )
    }

    fn request_with_tools(content: &str, tools: Option<Toggles>) -> ChatStreamReq {
        ChatStreamReq {
            stream_id: "test-stream".into(),
            conversation_id: None,
            target: ModelTarget::Local {
                model_id: "model".into(),
                _model_name: "Model".into(),
                _supports_vision: false,
            },
            messages: vec![ChatTurn {
                role: ChatRole::User,
                content: content.into(),
                reasoning: None,
                attachments: Vec::new(),
            }],
            temperature: None,
            max_tokens: Some(512),
            confirm_pdf_provider_id: None,
            tools,
            skills: Vec::new(),
        }
    }

    fn respond(request: Request, content: &str) {
        let body = format!(
            "data: {}\n\ndata: [DONE]\n\n",
            json!({"choices":[{"delta":{"content":content},"finish_reason":"stop"}]})
        );
        request.respond(Response::from_string(body)).unwrap();
    }

    #[test]
    fn web_search_intent_matches_search_keywords() {
        for text in [
            "find the weather in Paris",
            "Search for current prices",
            "google this for me",
            "Найди погоду в Москве",
            "погугли курс доллара",
            "фото Байкала",
            "цена на нефть",
        ] {
            assert!(wants_web_search(text), "{text}");
        }
        for text in [
            "Explain Rust ownership",
            "Напиши функцию сортировки",
            "Profile this binary",
            "centered layout",
        ] {
            assert!(!wants_web_search(text), "{text}");
        }
    }

    #[test]
    fn workspace_action_intent_matches_file_and_command_keywords() {
        for text in [
            "Создай файл notes.txt",
            "запиши результат в файл",
            "Сохрани этот текст",
            "выполни команду dir",
            "запусти тесты",
            "сделай файл отчёта",
            "Create a file with notes",
            "write the output to disk",
            "Save this result",
            "run the tests",
            "execute this command",
        ] {
            assert!(wants_workspace_action(text), "{text}");
        }
        for text in [
            "Explain Rust ownership",
            "Напиши функцию сортировки",
            "Profile this binary",
            "Привет, как дела?",
            "What is a virtual environment?",
        ] {
            assert!(!wants_workspace_action(text), "{text}");
        }
    }

    #[test]
    fn workspace_success_claims_are_detected() {
        for text in [
            "Файл создан.",
            "Файл сохранён.",
            "Файл сохранен.",
            "echo hello > notes.txt",
            "Команда выполнена.",
            "It works in a virtual environment.",
            "Работает в виртуальной среде.",
            "I created the file.",
            "The file created successfully.",
            "The command executed.",
        ] {
            assert!(claims_workspace_success(text), "{text}");
        }
        for text in [
            "I can create a file for you.",
            "Давай обсудим план.",
            "Here is a plan.",
        ] {
            assert!(!claims_workspace_success(text), "{text}");
        }
    }

    #[test]
    fn workspace_instruction_states_rules_in_user_language() {
        let turn = |role, content: &str| ChatTurn {
            role,
            content: content.into(),
            reasoning: None,
            attachments: Vec::new(),
        };
        let russian = [turn(ChatRole::User, "Создай файл")];
        let instruction = workspace_instruction("C:\\work\\demo", &russian);
        assert!(instruction.contains("demo"));
        assert!(instruction.contains("fs_write"));
        assert!(instruction.contains("fs_propose_edit"));
        assert!(instruction.contains("terminal_run"));
        assert!(instruction.contains("ЗАПРЕЩЕНО"));
        assert!(instruction.contains("виртуальной среде"));

        let english = [turn(ChatRole::User, "create a file")];
        let instruction = workspace_instruction("C:\\work\\demo", &english);
        assert!(instruction.contains("demo"));
        assert!(instruction.contains("fs_write"));
        assert!(instruction.contains("FORBIDDEN"));
        assert!(instruction.contains("virtual environment"));
    }

    #[test]
    fn web_instruction_follows_last_user_language() {
        let turn = |role, content: &str| ChatTurn {
            role,
            content: content.into(),
            reasoning: None,
            attachments: Vec::new(),
        };
        let russian = [
            turn(ChatRole::User, "Найди погоду"),
            turn(ChatRole::Assistant, "ok"),
        ];
        let english = [
            turn(ChatRole::User, "find the weather"),
            turn(ChatRole::Assistant, "ok"),
        ];
        assert!(web_instruction(&russian).contains("Никогда не выдумывай"));
        assert!(web_instruction(&english).contains("Never invent URLs"));
    }

    #[tokio::test]
    async fn web_directive_is_injected_only_when_web_tools_are_enabled() {
        for web in [true, false] {
            let server = Server::http("127.0.0.1:0").unwrap();
            let url = format!("http://{}/v1", server.server_addr());
            let (sender, receiver) = mpsc::channel();
            let thread = std::thread::spawn(move || {
                let mut request = server
                    .recv_timeout(Duration::from_secs(5))
                    .unwrap()
                    .unwrap();
                let body: Value = serde_json::from_reader(request.as_reader()).unwrap();
                sender.send(body).unwrap();
                respond(request, "ok");
            });
            let db = Db::open(Path::new(":memory:")).unwrap();
            let runtime = ChatRuntime::default();
            run_stream(
                &db,
                request(web, "Hello there"),
                endpoint(url, false),
                runtime.start("test-stream", "main").unwrap(),
                |_| true,
            )
            .await
            .unwrap();
            let body = receiver.recv().unwrap();
            thread.join().unwrap();
            let system = body["messages"]
                .as_array()
                .unwrap()
                .iter()
                .find(|message| message["role"].as_str() == Some("system"))
                .map(|message| message["content"].as_str().unwrap().to_owned());
            if web {
                assert!(system.unwrap().contains("web_search"));
                let has_web = body["tools"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|tool| tool["function"]["name"] == "web_search");
                assert!(has_web);
            } else {
                assert!(system.is_none());
                assert!(body.get("tools").is_none());
            }
        }
    }

    #[tokio::test]
    async fn http_error_reports_detail_and_removes_empty_assistant() {
        let server = Server::http("127.0.0.1:0").unwrap();
        let url = format!("http://{}/v1", server.server_addr());
        let thread = std::thread::spawn(move || {
            let request = server
                .recv_timeout(Duration::from_secs(5))
                .unwrap()
                .unwrap();
            request
                .respond(
                    Response::from_string(r#"{"error":{"message":"Invalid value for 'tools'","type":"invalid_request_error"}}"#)
                        .with_status_code(400),
                )
                .unwrap();
        });
        let db = Db::open(Path::new(":memory:")).unwrap();
        let runtime = ChatRuntime::default();
        let error = run_stream(
            &db,
            request(false, "hello"),
            endpoint(url, false),
            runtime.start("test-stream", "main").unwrap(),
            |_| true,
        )
        .await
        .err()
        .unwrap();
        thread.join().unwrap();
        assert_eq!(error.message, "HTTP 400: Invalid value for 'tools'");
        let chat = db.chats().unwrap().pop().unwrap();
        assert_eq!(chat.message_count, 1);
        let detail = db.chat(&chat.id).unwrap();
        assert_eq!(detail.messages.len(), 1);
        assert!(matches!(detail.messages[0].role, ChatRole::User));
    }

    #[tokio::test]
    async fn workspace_directive_is_injected_when_files_or_terminal_are_enabled() {
        for (toggles, expected) in [
            (Toggles::default(), false),
            (
                Toggles {
                    files: true,
                    ..Default::default()
                },
                true,
            ),
            (
                Toggles {
                    terminal: true,
                    ..Default::default()
                },
                true,
            ),
        ] {
            let server = Server::http("127.0.0.1:0").unwrap();
            let url = format!("http://{}/v1", server.server_addr());
            let (sender, receiver) = mpsc::channel();
            let thread = std::thread::spawn(move || {
                let mut request = server
                    .recv_timeout(Duration::from_secs(5))
                    .unwrap()
                    .unwrap();
                let body: Value = serde_json::from_reader(request.as_reader()).unwrap();
                sender.send(body).unwrap();
                respond(request, "ok");
            });
            let base = std::fs::canonicalize(std::env::temp_dir())
                .unwrap_or_else(|_| std::env::temp_dir());
            let dir = tempfile::Builder::new()
                .prefix("toku-chat-")
                .tempdir_in(base)
                .unwrap();
            let db = Db::open(Path::new(":memory:")).unwrap();
            db.set_tool_setting("workspace", dir.path().to_str())
                .unwrap();
            let runtime = ChatRuntime::default();
            run_stream(
                &db,
                request_with_tools("create a file", Some(toggles)),
                endpoint(url, false),
                runtime.start("test-stream", "main").unwrap(),
                |_| true,
            )
            .await
            .unwrap();
            let body = receiver.recv().unwrap();
            thread.join().unwrap();
            let system = body["messages"]
                .as_array()
                .unwrap()
                .iter()
                .find(|message| message["role"].as_str() == Some("system"))
                .map(|message| message["content"].as_str().unwrap().to_owned());
            if expected {
                let system = system.expect("workspace directive");
                assert!(system.contains("fs_write"));
                assert!(system.contains("FORBIDDEN"));
                assert!(system.contains(dir.path().file_name().unwrap().to_str().unwrap()));
            } else {
                assert!(system.is_none());
            }
        }
    }

    #[tokio::test]
    async fn local_workspace_success_claim_forces_one_tool_retry() {
        let server = Server::http("127.0.0.1:0").unwrap();
        let url = format!("http://{}/v1", server.server_addr());
        let (sender, receiver) = mpsc::channel();
        let thread = std::thread::spawn(move || {
            for index in 0..3 {
                let mut request = server
                    .recv_timeout(Duration::from_secs(5))
                    .unwrap()
                    .unwrap();
                let body: Value = serde_json::from_reader(request.as_reader()).unwrap();
                sender.send((index, body)).unwrap();
                if index == 1 {
                    request
                        .respond(Response::from_string(
                            "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"call_mock\",\"type\":\"function\",\"function\":{\"name\":\"fs_read\",\"arguments\":\"{\\\"path\\\":\\\"sample.txt\\\"}\"}}]},\"finish_reason\":\"tool_calls\"}]}\n\ndata: [DONE]\n\n",
                        ))
                        .unwrap();
                } else {
                    respond(
                        request,
                        if index == 0 {
                            "Файл создан: notes.txt."
                        } else {
                            "Готово."
                        },
                    );
                }
            }
        });
        let base =
            std::fs::canonicalize(std::env::temp_dir()).unwrap_or_else(|_| std::env::temp_dir());
        let dir = tempfile::Builder::new()
            .prefix("toku-chat-")
            .tempdir_in(base)
            .unwrap();
        std::fs::write(dir.path().join("sample.txt"), "fixture").unwrap();
        let db = Db::open(Path::new(":memory:")).unwrap();
        db.set_tool_setting("workspace", dir.path().to_str())
            .unwrap();
        let runtime = ChatRuntime::default();
        let result = run_stream(
            &db,
            request_with_tools(
                "Создай файл notes.txt с текстом hello",
                Some(Toggles {
                    files: true,
                    ..Default::default()
                }),
            ),
            endpoint(url, true),
            runtime.start("test-stream", "main").unwrap(),
            |_| true,
        )
        .await
        .unwrap();
        let first = receiver.recv().unwrap();
        let second = receiver.recv().unwrap();
        let third = receiver.recv().unwrap();
        thread.join().unwrap();
        assert_eq!(first.0, 0);
        assert!(first.1.get("tool_choice").is_none());
        assert_eq!(second.0, 1);
        assert_eq!(second.1["tool_choice"], json!("required"));
        assert!(second.1.get("tools").is_some());
        assert_eq!(third.0, 2);
        assert!(third.1.get("tool_choice").is_none());
        assert_eq!(
            db.chat(&result.conversation_id).unwrap().messages[1].content,
            "Готово."
        );
    }

    #[tokio::test]
    async fn provider_target_does_not_force_workspace_tool_retry() {
        let server = Server::http("127.0.0.1:0").unwrap();
        let url = format!("http://{}/v1", server.server_addr());
        let (sender, receiver) = mpsc::channel();
        let thread = std::thread::spawn(move || {
            let mut request = server
                .recv_timeout(Duration::from_secs(5))
                .unwrap()
                .unwrap();
            let body: Value = serde_json::from_reader(request.as_reader()).unwrap();
            sender.send(body).unwrap();
            respond(request, "Файл создан.");
        });
        let db = Db::open(Path::new(":memory:")).unwrap();
        let runtime = ChatRuntime::default();
        let result = run_stream(
            &db,
            request_with_tools(
                "Создай файл notes.txt",
                Some(Toggles {
                    files: true,
                    ..Default::default()
                }),
            ),
            endpoint(url, false),
            runtime.start("test-stream", "main").unwrap(),
            |_| true,
        )
        .await
        .unwrap();
        thread.join().unwrap();
        let body = receiver.recv().unwrap();
        assert!(body.get("tool_choice").is_none());
        assert!(receiver.try_recv().is_err());
        assert_eq!(
            db.chat(&result.conversation_id).unwrap().messages[1].content,
            "Файл создан."
        );
    }

    #[tokio::test]
    async fn local_template_parser_error_retries_once_without_tools() {
        let server = Server::http("127.0.0.1:0").unwrap();
        let url = format!("http://{}/v1", server.server_addr());
        let (sender, receiver) = mpsc::channel();
        let thread = std::thread::spawn(move || {
            for index in 0..2 {
                let mut request = server
                    .recv_timeout(Duration::from_secs(5))
                    .unwrap()
                    .unwrap();
                let body: Value = serde_json::from_reader(request.as_reader()).unwrap();
                sender.send((index, body)).unwrap();
                if index == 0 {
                    request
                        .respond(
                            Response::from_string(
                                "Unable to generate parser for this template: gemma3",
                            )
                            .with_status_code(400),
                        )
                        .unwrap();
                } else {
                    respond(request, "ok");
                }
            }
        });
        let db = Db::open(Path::new(":memory:")).unwrap();
        let runtime = ChatRuntime::default();
        let result = run_stream(
            &db,
            request_with_tools(
                "hello",
                Some(Toggles {
                    files: true,
                    ..Default::default()
                }),
            ),
            endpoint(url, true),
            runtime.start("test-stream", "main").unwrap(),
            |_| true,
        )
        .await
        .unwrap();
        let first = receiver.recv().unwrap();
        let second = receiver.recv().unwrap();
        thread.join().unwrap();
        assert!(first.1.get("tools").is_some());
        assert!(second.1.get("tools").is_none());
        assert!(second.1.get("tool_choice").is_none());
        let messages = second.1["messages"].as_array().unwrap();
        assert_eq!(messages[0]["role"], "system");
        assert!(messages[0]["content"]
            .as_str()
            .unwrap()
            .contains("Tools are unavailable"));
        assert_eq!(
            db.chat(&result.conversation_id).unwrap().messages[1].content,
            "ok"
        );
    }

    #[tokio::test]
    async fn local_template_parser_error_keeps_original_error_when_retry_fails() {
        let server = Server::http("127.0.0.1:0").unwrap();
        let url = format!("http://{}/v1", server.server_addr());
        let thread = std::thread::spawn(move || {
            for index in 0..2 {
                let request = server
                    .recv_timeout(Duration::from_secs(5))
                    .unwrap()
                    .unwrap();
                request
                    .respond(
                        Response::from_string(if index == 0 {
                            "Unable to generate parser for this template: gemma3"
                        } else {
                            "Retry failed for another reason"
                        })
                        .with_status_code(400),
                    )
                    .unwrap();
            }
        });
        let db = Db::open(Path::new(":memory:")).unwrap();
        let runtime = ChatRuntime::default();
        let error = run_stream(
            &db,
            request_with_tools(
                "hello",
                Some(Toggles {
                    files: true,
                    ..Default::default()
                }),
            ),
            endpoint(url, true),
            runtime.start("test-stream", "main").unwrap(),
            |_| true,
        )
        .await
        .err()
        .unwrap();
        thread.join().unwrap();
        assert!(error
            .message
            .contains("Unable to generate parser for this template"));
        assert!(!error.message.contains("another reason"));
    }

    #[tokio::test]
    async fn local_search_intent_retries_once_with_forced_web_search() {
        let server = Server::http("127.0.0.1:0").unwrap();
        let url = format!("http://{}/v1", server.server_addr());
        let (sender, receiver) = mpsc::channel();
        let thread = std::thread::spawn(move || {
            for index in 0..2 {
                let mut request = server
                    .recv_timeout(Duration::from_secs(5))
                    .unwrap()
                    .unwrap();
                let body: Value = serde_json::from_reader(request.as_reader()).unwrap();
                sender.send((index, body)).unwrap();
                respond(
                    request,
                    if index == 0 {
                        "Погода неизвестна."
                    } else {
                        "В Москве солнечно."
                    },
                );
            }
        });
        let db = Db::open(Path::new(":memory:")).unwrap();
        let runtime = ChatRuntime::default();
        let result = run_stream(
            &db,
            request(true, "Найди погоду в Москве"),
            endpoint(url, true),
            runtime.start("test-stream", "main").unwrap(),
            |_| true,
        )
        .await
        .unwrap();
        let first = receiver.recv().unwrap();
        let second = receiver.recv().unwrap();
        thread.join().unwrap();
        assert_eq!(first.0, 0);
        assert!(first.1.get("tool_choice").is_none());
        let has_web = first.1["tools"]
            .as_array()
            .unwrap()
            .iter()
            .any(|tool| tool["function"]["name"] == "web_search");
        assert!(has_web);
        assert_eq!(second.0, 1);
        assert_eq!(
            second.1["tool_choice"],
            json!({"type": "function", "function": {"name": "web_search"}})
        );
        assert_eq!(
            db.chat(&result.conversation_id).unwrap().messages[1].content,
            "В Москве солнечно."
        );
    }
}
