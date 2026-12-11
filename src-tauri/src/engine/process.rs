use std::collections::VecDeque;
use std::io;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{ExitStatus, Stdio};
use std::sync::Arc;
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::process::{Child, Command};
use tokio::sync::{oneshot, watch, Mutex};
use tokio::task::JoinHandle;
use tokio::time::{self, Instant};
use uuid::Uuid;

use super::{
    engine_error, now_ms, EngineInstall, EngineLaunchReq, EngineMemoryPlan, EngineState,
    EngineStatus,
};
use crate::error::{AppError, AppResult};

const HEALTH_TIMEOUT: Duration = Duration::from_secs(120);
const HEALTH_INTERVAL: Duration = Duration::from_millis(250);
const STOP_TIMEOUT: Duration = Duration::from_secs(5);
const STOP_RELEASE_TIMEOUT: Duration = Duration::from_secs(30);
const STDERR_LIMIT: usize = 4096;

type StatusObserver = Box<dyn Fn(EngineStatus) + Send + Sync>;
type StatusReply = oneshot::Sender<AppResult<EngineStatus>>;

pub(crate) struct PendingLaunch(oneshot::Receiver<AppResult<EngineStatus>>);

impl PendingLaunch {
    pub(crate) async fn finish(self) -> AppResult<EngineStatus> {
        self.0
            .await
            .map_err(|error| process_error("engine_launch", error))?
    }
}

pub(crate) struct LaunchConfig {
    pub model: PathBuf,
    pub model_id: Option<String>,
    pub args: Vec<String>,
    pub mmproj: Option<PathBuf>,
    pub memory_plan: Option<EngineMemoryPlan>,
}

#[derive(Default)]
struct RuntimeState {
    status: EngineStatus,
    api_token: Option<String>,
    stop: Option<oneshot::Sender<StatusReply>>,
    supervisor: Option<JoinHandle<()>>,
}

pub struct EngineRuntime {
    state: Arc<Mutex<RuntimeState>>,
    pub(crate) install_gate: Arc<Mutex<()>>,
    // Dropping the runtime wakes its supervisor, even if a command was cancelled.
    shutdown: watch::Sender<bool>,
}

impl Default for EngineRuntime {
    fn default() -> Self {
        Self {
            state: Arc::default(),
            install_gate: Arc::default(),
            shutdown: watch::channel(false).0,
        }
    }
}

impl EngineRuntime {
    pub async fn status(&self) -> EngineStatus {
        self.state.lock().await.status.clone()
    }

    pub async fn local_endpoint(&self) -> Option<(u16, String)> {
        let state = self.state.lock().await;
        ready_endpoint(&state)
    }

    pub(crate) async fn local_endpoint_for(&self, model_id: &str) -> Option<(u16, String, u32)> {
        let state = self.state.lock().await;
        if state.status.model_id.as_deref() != Some(model_id) {
            return None;
        }
        let (port, token) = ready_endpoint(&state)?;
        let context = state.status.memory_plan.as_ref()?.ctx;
        Some((port, token, context))
    }

    pub(crate) async fn shutdown(&self) {
        let supervisor = {
            let mut state = self.state.lock().await;
            self.shutdown.send_replace(true);
            state.supervisor.take()
        };
        if let Some(supervisor) = supervisor {
            let _ = supervisor.await;
        }
    }

    pub(crate) async fn restore_install(&self, install: &EngineInstall) -> EngineStatus {
        let mut state = self.state.lock().await;
        if state.status.state == EngineState::NotInstalled {
            state.status = EngineStatus::installed(install);
        }
        state.status.clone()
    }

    pub(crate) async fn record_install(&self, install: &EngineInstall) -> EngineStatus {
        let mut state = self.state.lock().await;
        if !matches!(
            state.status.state,
            EngineState::Starting | EngineState::Ready | EngineState::Stopping
        ) {
            state.status = EngineStatus::installed(install);
        }
        state.status.clone()
    }

    pub async fn launch(
        &self,
        install: &EngineInstall,
        req: &EngineLaunchReq,
    ) -> AppResult<EngineStatus> {
        self.begin_legacy_launch(install, req, |_| {})
            .await?
            .finish()
            .await
    }

    pub(crate) async fn begin_legacy_launch(
        &self,
        install: &EngineInstall,
        req: &EngineLaunchReq,
        on_status: impl Fn(EngineStatus) + Send + Sync + 'static,
    ) -> AppResult<PendingLaunch> {
        self.begin_launch(
            install,
            LaunchConfig {
                model: req.model_path.clone().into(),
                model_id: None,
                args: vec![
                    "-c".into(),
                    req.ctx.unwrap_or(4096).to_string(),
                    "-ngl".into(),
                    req.n_gpu_layers.unwrap_or(0).to_string(),
                    "--jinja".into(),
                ],
                mmproj: None,
                memory_plan: None,
            },
            on_status,
        )
        .await
    }

    pub(crate) async fn ensure_idle(&self) -> AppResult<()> {
        check_idle(self.state.lock().await.status.state)
    }

    pub(crate) async fn begin_launch(
        &self,
        install: &EngineInstall,
        req: LaunchConfig,
        on_status: impl Fn(EngineStatus) + Send + Sync + 'static,
    ) -> AppResult<PendingLaunch> {
        let mut state = self.state.lock().await;
        if *self.shutdown.borrow() {
            return Err(process_error(
                "engine_launch",
                "Application is shutting down",
            ));
        }
        check_idle(state.status.state)?;
        let health = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(HEALTH_INTERVAL)
            .build()
            .map_err(|error| process_error("engine_launch", error))?;
        let (stop, stop_request) = oneshot::channel();
        let (launched, response) = oneshot::channel();
        let installed = EngineStatus::installed(install);
        let status = EngineStatus {
            state: EngineState::Starting,
            model_id: req.model_id.clone(),
            run_id: Some(Uuid::new_v4().simple().to_string()),
            started_at_ms: Some(now_ms()),
            memory_plan: req.memory_plan.clone(),
            ..installed.clone()
        };
        state.status = status.clone();
        state.api_token = None;
        state.stop = Some(stop);
        on_status(status.clone());
        state.supervisor = Some(tokio::spawn(
            Supervisor {
                state: Arc::clone(&self.state),
                status,
                installed,
                on_status: Box::new(on_status),
                stop_request,
                shutdown: self.shutdown.subscribe(),
            }
            .run(install.clone(), req, health, launched),
        ));
        Ok(PendingLaunch(response))
    }

    pub async fn stop(&self, run_id: &str) -> AppResult<EngineStatus> {
        self.stop_with_status(run_id, |_| {}).await
    }

    pub(crate) async fn stop_with_status(
        &self,
        run_id: &str,
        on_status: impl Fn(EngineStatus),
    ) -> AppResult<EngineStatus> {
        let mut state = self.state.lock().await;
        if state.status.run_id.as_deref() != Some(run_id) {
            return Err(process_error("engine_stop", "Run ID is no longer active"));
        }
        let stop = state
            .stop
            .take()
            .ok_or_else(|| process_error("engine_stop", "Engine is not running"))?;
        let (reply, result) = oneshot::channel();
        stop.send(reply)
            .map_err(|_| process_error("engine_stop", "Engine supervisor has exited"))?;
        state.status.state = EngineState::Stopping;
        state.api_token = None;
        on_status(state.status.clone());
        drop(state);
        result
            .await
            .map_err(|error| process_error("engine_stop", error))?
    }
}

fn ready_endpoint(state: &RuntimeState) -> Option<(u16, String)> {
    if state.status.state != EngineState::Ready {
        return None;
    }
    Some((state.status.port?, state.api_token.clone()?))
}

struct Supervisor {
    state: Arc<Mutex<RuntimeState>>,
    installed: EngineStatus,
    status: EngineStatus,
    on_status: StatusObserver,
    stop_request: oneshot::Receiver<StatusReply>,
    shutdown: watch::Receiver<bool>,
}

enum Signal {
    Exit(io::Result<ExitStatus>),
    Stop(Option<StatusReply>),
}

impl Supervisor {
    async fn run(
        mut self,
        install: EngineInstall,
        req: LaunchConfig,
        client: reqwest::Client,
        launched: StatusReply,
    ) {
        let token = Uuid::new_v4().simple().to_string();
        let deadline = Instant::now() + HEALTH_TIMEOUT;
        for attempt in 1..=3 {
            let port = match pick_free_port() {
                Ok(port) => port,
                Err(error) => {
                    let _ = launched.send(Ok(self.fail(error.to_string()).await));
                    return;
                }
            };
            let running = Running::spawn(&install, &req, port, &token);
            let mut running = match running {
                Ok(running) => running,
                Err(error) => {
                    let _ = launched.send(Ok(self.fail(error.to_string()).await));
                    return;
                }
            };
            self.status.port = Some(port);
            {
                let mut state = self.state.lock().await;
                state.status.port = Some(port);
            }

            let startup = tokio::select! {
                biased;
                reply = &mut self.stop_request => Some(Signal::Stop(reply.ok())),
                _ = self.shutdown.changed() => Some(Signal::Stop(None)),
                exited = running.child.wait() => Some(Signal::Exit(exited)),
                ready = time::timeout_at(deadline, wait_for_health(&client, port, &token)) => {
                    if ready.is_err() {
                        let _ = running.terminate(Instant::now() + STOP_TIMEOUT).await;
                        let _ = launched.send(Ok(self.fail("Engine health check timed out".into()).await));
                        return;
                    }
                    None
                }
            };

            match startup {
                Some(Signal::Exit(result)) => {
                    let error = running.exit_message(result, &token).await;
                    if attempt < 3 && Instant::now() < deadline && port_collision(port, &error) {
                        continue;
                    }
                    let _ = launched.send(Ok(self.fail(error).await));
                }
                Some(Signal::Stop(reply)) => {
                    let status = self.finish_stop(running, port, reply).await;
                    let _ = launched.send(Ok(status));
                }
                None => {
                    // Closing the health connection here leaves no pooled
                    // connection open when the engine is later stopped.
                    drop(client);
                    let ready = {
                        let mut state = self.state.lock().await;
                        if state.status.state == EngineState::Starting {
                            self.status.state = EngineState::Ready;
                            state.status = self.status.clone();
                            state.api_token = Some(token.clone());
                            (self.on_status)(self.status.clone());
                        }
                        state.status.clone()
                    };
                    let _ = launched.send(Ok(ready));
                    let signal = tokio::select! {
                        biased;
                        reply = &mut self.stop_request => Signal::Stop(reply.ok()),
                        _ = self.shutdown.changed() => Signal::Stop(None),
                        exited = running.child.wait() => Signal::Exit(exited),
                    };
                    match signal {
                        Signal::Exit(result) => {
                            let error = running.exit_message(result, &token).await;
                            self.fail(error).await;
                        }
                        Signal::Stop(reply) => {
                            self.finish_stop(running, port, reply).await;
                        }
                    }
                }
            }
            return;
        }
    }

    async fn fail(&mut self, error: String) -> EngineStatus {
        self.status.state = EngineState::Failed;
        self.status.port = None;
        self.status.error = Some(error);
        self.finish(self.status.clone()).await;
        self.status.clone()
    }

    async fn finish(&self, status: EngineStatus) {
        let mut state = self.state.lock().await;
        state.stop = None;
        state.api_token = None;
        state.status = status.clone();
        if !*self.shutdown.borrow() {
            (self.on_status)(status);
        }
    }

    async fn finish_stop(
        &mut self,
        mut running: Running,
        port: u16,
        reply: Option<StatusReply>,
    ) -> EngineStatus {
        let deadline = Instant::now() + STOP_RELEASE_TIMEOUT;
        let stopped = running.terminate(deadline).await;
        drop(running);
        let result = match stopped {
            Ok(()) if reply.is_none() => Ok(()),
            Ok(()) => wait_for_port_release(port, deadline).await,
            Err(error) => Err(process_error("engine_stop", error)),
        };
        let (status, response) = match result {
            Ok(()) => {
                self.finish(self.installed.clone()).await;
                (self.installed.clone(), Ok(self.installed.clone()))
            }
            Err(error) => (self.fail(error.message.clone()).await, Err(error)),
        };
        if let Some(reply) = reply {
            let _ = reply.send(response);
        }
        status
    }
}

fn check_idle(state: EngineState) -> AppResult<()> {
    if matches!(
        state,
        EngineState::Starting | EngineState::Ready | EngineState::Stopping
    ) {
        return Err(process_error(
            "engine_launch",
            "An engine process is already active",
        ));
    }
    Ok(())
}

pub fn pick_free_port() -> io::Result<u16> {
    TcpListener::bind(("127.0.0.1", 0))?
        .local_addr()
        .map(|addr| addr.port())
}

async fn wait_for_port_release(port: u16, deadline: Instant) -> AppResult<()> {
    loop {
        match TcpListener::bind(("127.0.0.1", port)) {
            Ok(_) => return Ok(()),
            Err(error) if error.kind() == io::ErrorKind::AddrInUse && Instant::now() < deadline => {
                time::sleep_until((Instant::now() + Duration::from_millis(100)).min(deadline))
                    .await;
            }
            Err(error) => {
                return Err(process_error(
                    "engine_stop",
                    format!("Port {port} is not free: {error}"),
                ))
            }
        }
    }
}

fn port_collision(port: u16, error: &str) -> bool {
    let error = error.to_ascii_lowercase();
    error.contains("address already in use")
        || error.contains("couldn't bind")
        || TcpListener::bind(("127.0.0.1", port))
            .is_err_and(|error| error.kind() == io::ErrorKind::AddrInUse)
}

async fn wait_for_health(client: &reqwest::Client, port: u16, token: &str) {
    let url = format!("http://127.0.0.1:{port}/health");
    let mut ticks = time::interval(HEALTH_INTERVAL);
    ticks.set_missed_tick_behavior(time::MissedTickBehavior::Delay);
    loop {
        ticks.tick().await;
        if client
            .get(&url)
            .bearer_auth(token)
            .send()
            .await
            .is_ok_and(|response| response.status() == reqwest::StatusCode::OK)
        {
            return;
        }
    }
}

pub(super) fn engine_command(install: &EngineInstall) -> Command {
    let exe = Path::new(&install.executable);
    let exe = if exe.is_absolute() {
        exe.to_path_buf()
    } else {
        Path::new(&install.path).join(exe)
    };
    let mut command = Command::new(&exe);
    command.kill_on_drop(true).stdin(Stdio::null());
    if let Some(parent) = exe.parent() {
        command.current_dir(parent);
    }
    for (name, _) in std::env::vars_os() {
        if name
            .to_string_lossy()
            .to_ascii_uppercase()
            .starts_with("LLAMA_ARG_")
        {
            command.env_remove(name);
        }
    }
    #[cfg(windows)]
    command.creation_flags(windows::Win32::System::Threading::CREATE_NO_WINDOW.0);
    command
}

struct Running {
    group: platform::ProcessGroup,
    child: Child,
    stderr: JoinHandle<Vec<u8>>,
}

impl Running {
    fn spawn(
        install: &EngineInstall,
        req: &LaunchConfig,
        port: u16,
        token: &str,
    ) -> io::Result<Self> {
        let mut command = engine_command(install);
        let model = std::env::current_dir()?.join(&req.model);
        if req.model.as_os_str().is_empty() || !model.is_absolute() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Invalid model path",
            ));
        }
        command.arg("-m").arg(model).args(&req.args);
        if let Some(projector) = &req.mmproj {
            command.arg("--mmproj").arg(projector);
        }
        command
            .args([
                "--host",
                "127.0.0.1",
                "--port",
                &port.to_string(),
                "--api-key",
                token,
            ])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let (mut child, group) = platform::spawn(command)?;
        if let Some(mut stdout) = child.stdout.take() {
            tokio::spawn(async move {
                let _ = tokio::io::copy(&mut stdout, &mut tokio::io::sink()).await;
            });
        }
        let stderr = child
            .stderr
            .take()
            .ok_or_else(|| io::Error::other("Engine stderr pipe is missing"))?;
        Ok(Self {
            child,
            group,
            stderr: tokio::spawn(read_tail(stderr)),
        })
    }

    async fn terminate(&mut self, deadline: Instant) -> io::Result<()> {
        #[cfg(unix)]
        {
            self.group.signal(libc::SIGTERM)?;
            let _ = time::timeout_at(
                (Instant::now() + Duration::from_secs(2)).min(deadline),
                self.child.wait(),
            )
            .await;
        }
        self.group.kill()?;
        time::timeout_at(deadline, self.child.wait())
            .await
            .map_err(|_| {
                io::Error::new(io::ErrorKind::TimedOut, "Engine process did not exit")
            })??;
        Ok(())
    }

    async fn exit_message(mut self, result: io::Result<ExitStatus>, token: &str) -> String {
        let _ = self.group.kill();
        if let Ok(Ok(bytes)) = time::timeout(Duration::from_millis(500), &mut self.stderr).await {
            let text = String::from_utf8_lossy(&bytes).replace(token, "[redacted]");
            if !text.trim().is_empty() {
                let mut start = text.len().saturating_sub(STDERR_LIMIT);
                while !text.is_char_boundary(start) {
                    start += 1;
                }
                return text[start..].trim().to_owned();
            }
        }
        match result {
            Ok(status) => format!("Engine exited with {status}"),
            Err(error) => format!("Could not wait for engine process: {error}"),
        }
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        self.stderr.abort();
    }
}

async fn read_tail(mut stream: impl AsyncRead + Unpin) -> Vec<u8> {
    let mut tail = VecDeque::with_capacity(STDERR_LIMIT);
    let mut buffer = [0; STDERR_LIMIT];
    while let Ok(count @ 1..) = stream.read(&mut buffer).await {
        let discard = (tail.len() + count).saturating_sub(STDERR_LIMIT);
        tail.drain(..discard);
        tail.extend(&buffer[..count]);
    }
    tail.into()
}

fn process_error(code: &'static str, error: impl ToString) -> AppError {
    engine_error(code, error, true)
}

#[cfg(unix)]
pub(crate) mod platform {
    use super::*;

    pub(crate) struct ProcessGroup(i32);

    impl ProcessGroup {
        pub(super) fn signal(&self, signal: i32) -> io::Result<()> {
            // The PID was obtained from our child after creating its group.
            if unsafe { libc::killpg(self.0, signal) } == 0 {
                return Ok(());
            }
            let error = io::Error::last_os_error();
            if error.raw_os_error() == Some(libc::ESRCH) {
                Ok(())
            } else {
                Err(error)
            }
        }

        pub(crate) fn kill(&self) -> io::Result<()> {
            self.signal(libc::SIGKILL)
        }
    }

    impl Drop for ProcessGroup {
        fn drop(&mut self) {
            let _ = self.kill();
        }
    }

    pub(crate) fn spawn(mut command: Command) -> io::Result<(Child, ProcessGroup)> {
        let child = command.process_group(0).spawn()?;
        let pid = child
            .id()
            .and_then(|id| i32::try_from(id).ok())
            .ok_or_else(|| io::Error::other("Engine process ID is unavailable"))?;
        Ok((child, ProcessGroup(pid)))
    }
}

#[cfg(windows)]
pub(crate) mod platform {
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Thread32First, Thread32Next, TH32CS_SNAPTHREAD, THREADENTRY32,
    };
    use windows::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
        SetInformationJobObject, TerminateJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
        JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    };
    use windows::Win32::System::Threading::{
        OpenThread, ResumeThread, CREATE_NO_WINDOW, CREATE_SUSPENDED, THREAD_SUSPEND_RESUME,
    };

    use super::*;

    pub(crate) struct ProcessGroup(OwnedHandle);

    impl ProcessGroup {
        fn handle(&self) -> HANDLE {
            HANDLE(self.0.as_raw_handle())
        }

        pub(crate) fn kill(&self) -> io::Result<()> {
            // The handle remains open until the group is dropped.
            unsafe { TerminateJobObject(self.handle(), 1) }.map_err(io::Error::other)
        }
    }

    pub(crate) fn spawn(mut command: Command) -> io::Result<(Child, ProcessGroup)> {
        // The job handle is owned immediately, including on all error paths.
        let handle = unsafe { CreateJobObjectW(None, PCWSTR::null()) }.map_err(io::Error::other)?;
        let group = ProcessGroup(unsafe { OwnedHandle::from_raw_handle(handle.0) });
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        unsafe {
            SetInformationJobObject(
                group.handle(),
                JobObjectExtendedLimitInformation,
                std::ptr::from_ref(&limits).cast(),
                std::mem::size_of_val(&limits) as u32,
            )
        }
        .map_err(io::Error::other)?;
        // The child's initial thread cannot run or spawn descendants until
        // it has been added to the kill-on-close job.
        let child = command
            .kill_on_drop(true)
            .creation_flags((CREATE_NO_WINDOW | CREATE_SUSPENDED).0)
            .spawn()?;
        let handle = child
            .raw_handle()
            .ok_or_else(|| io::Error::other("Engine process handle is unavailable"))?;
        unsafe { AssignProcessToJobObject(group.handle(), HANDLE(handle)) }
            .map_err(io::Error::other)?;
        let pid = child
            .id()
            .ok_or_else(|| io::Error::other("Engine process ID is unavailable"))?;
        resume_initial_thread(pid)?;
        Ok((child, group))
    }

    fn resume_initial_thread(pid: u32) -> io::Result<()> {
        let snapshot =
            unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) }.map_err(io::Error::other)?;
        let _snapshot_owner = unsafe { OwnedHandle::from_raw_handle(snapshot.0) };
        let entry_size = std::mem::size_of::<THREADENTRY32>() as u32;
        let mut entry = THREADENTRY32 {
            dwSize: entry_size,
            ..THREADENTRY32::default()
        };
        unsafe { Thread32First(snapshot, &mut entry) }.map_err(io::Error::other)?;
        loop {
            if entry.th32OwnerProcessID == pid {
                let thread =
                    unsafe { OpenThread(THREAD_SUSPEND_RESUME, false, entry.th32ThreadID) }
                        .map_err(io::Error::other)?;
                let _thread_owner = unsafe { OwnedHandle::from_raw_handle(thread.0) };
                return if unsafe { ResumeThread(thread) } == u32::MAX {
                    Err(io::Error::last_os_error())
                } else {
                    Ok(())
                };
            }
            entry.dwSize = entry_size;
            unsafe { Thread32Next(snapshot, &mut entry) }.map_err(io::Error::other)?;
        }
    }
}
