use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use serde::Serialize;
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::process::Command;
use tokio_util::sync::CancellationToken;

use super::process;
use crate::chat::{ActiveStream, Decision};
use crate::error::{AppError, AppResult};

const COMMAND_LIMIT: usize = 4096;
const OUTPUT_LIMIT: usize = 16 * 1024;
const TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Clone)]
pub(crate) struct Proposal {
    workspace: PathBuf,
    command: String,
    danger: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Output {
    pub stdout: String,
    pub stderr: String,
    pub exit_code: Option<i32>,
    pub truncated: bool,
}

fn invalid(message: &str) -> AppError {
    AppError::new("terminal_invalid", message, false)
}

fn danger(command: &str) -> bool {
    let command = command.to_ascii_lowercase();
    [
        "rm -rf",
        "rm -fr",
        "rmdir /s",
        "del /s",
        "del /q",
        "del /f",
        "format ",
        "diskpart",
        "shutdown",
        "reboot",
        "reg delete",
        "taskkill",
        "stop-process",
        "remove-item -recurse",
        "remove-item -force",
        "invoke-expression",
        "iex ",
        "powershell -enc",
        "bitsadmin",
        "> /dev/sd",
        "mkfs",
        "dd if=",
    ]
    .iter()
    .any(|pattern| command.contains(pattern))
}

pub(crate) fn validate(command: &str) -> AppResult<()> {
    let command = command.trim();
    if command.is_empty() {
        return Err(invalid("Enter a command to run"));
    }
    if command.len() > COMMAND_LIMIT || command.contains('\0') {
        return Err(invalid("The command is too long or contains a null byte"));
    }
    Ok(())
}

impl Proposal {
    pub(crate) fn new(workspace: &Path, command: &str) -> AppResult<Self> {
        validate(command)?;
        super::files::Workspace::open(workspace)?;
        Ok(Self {
            workspace: workspace.to_owned(),
            command: command.into(),
            danger: danger(command),
        })
    }

    pub(crate) fn command(&self) -> &str {
        &self.command
    }

    pub(crate) fn cwd(&self) -> String {
        self.workspace.to_string_lossy().into_owned()
    }

    pub(crate) fn is_dangerous(&self) -> bool {
        self.danger
    }

    /// Registers a one-use approval, calls `ask` so the caller can surface the
    /// card, then runs only the command approved for this exact tool call.
    pub(crate) async fn execute(
        &self,
        job: &ActiveStream,
        call: &str,
        ask: impl FnOnce(&Self),
    ) -> AppResult<Option<Output>> {
        let decision = job.wait_for_decision(call, true, || ask(self)).await?;
        let Decision::Approve(Some(command)) = decision else {
            return Ok(None);
        };
        validate(&command)?;
        run(&self.workspace, &command, &job.token).await.map(Some)
    }
}

async fn run(workspace: &Path, command: &str, token: &CancellationToken) -> AppResult<Output> {
    let _workspace = super::files::Workspace::open(workspace)?;
    if token.is_cancelled() {
        return Err(cancelled());
    }
    #[cfg(windows)]
    let mut command_process = {
        let system =
            std::env::var_os("SystemRoot").ok_or_else(|| invalid("SystemRoot is missing"))?;
        let mut process = Command::new(PathBuf::from(system).join("System32").join("cmd.exe"));
        process
            .args(["/d", "/s", "/c"])
            .raw_arg(format!("\"{command}\""));
        process
    };
    #[cfg(unix)]
    let mut command_process = {
        let mut process = Command::new("/bin/sh");
        process.args(["-c", command]);
        process
    };
    command_process
        .current_dir(workspace)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let (mut child, group) =
        process::spawn(command_process).map_err(|_| invalid("The command could not be started"))?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| invalid("Missing command output"))?;
    let stderr = child
        .stderr
        .take()
        .ok_or_else(|| invalid("Missing command error output"))?;

    let result = tokio::select! {
        biased;
        _ = token.cancelled() => {
            Err(cancelled())
        }
        result = tokio::time::timeout(TIMEOUT, async {
            tokio::try_join!(capture(stdout), capture(stderr), async {
                let status = child.wait().await?;
                let _ = group.kill();
                Ok(status)
            })
        }) => result.map_err(|_| timed_out()).and_then(|output| {
            output.map_err(|_| invalid("The command output could not be read"))
        }),
    };
    if result.is_err() {
        let _ = group.kill();
        let _ = child.kill().await;
    }
    let ((stdout, stdout_truncated), (stderr, stderr_truncated), status) = result?;
    Ok(Output {
        stdout,
        stderr,
        exit_code: status.code(),
        truncated: stdout_truncated || stderr_truncated,
    })
}

async fn capture(mut input: impl AsyncRead + Unpin) -> std::io::Result<(String, bool)> {
    let mut bytes = Vec::new();
    let mut buffer = [0; 4096];
    let mut truncated = false;
    loop {
        let count = input.read(&mut buffer).await?;
        if count == 0 {
            break;
        }
        let kept = count.min(OUTPUT_LIMIT - bytes.len());
        bytes.extend_from_slice(&buffer[..kept]);
        truncated |= kept < count;
    }
    let text = decode(&bytes);
    truncated |= text.len() > OUTPUT_LIMIT;
    Ok((super::files::bound(&text, OUTPUT_LIMIT).into(), truncated))
}

fn decode(bytes: &[u8]) -> String {
    if let Ok(text) = std::str::from_utf8(bytes) {
        return text.to_owned();
    }
    #[cfg(windows)]
    {
        use windows::Win32::Globalization::{MultiByteToWideChar, MULTI_BYTE_TO_WIDE_CHAR_FLAGS};
        // CP_OEMCP: cmd.exe and native tools write OEM code pages on Windows.
        let codepage = 1u32;
        let flags = MULTI_BYTE_TO_WIDE_CHAR_FLAGS(0);
        unsafe {
            let needed = MultiByteToWideChar(codepage, flags, bytes, None);
            if needed > 0 {
                let mut wide = vec![0u16; needed as usize];
                let written = MultiByteToWideChar(codepage, flags, bytes, Some(&mut wide));
                if written > 0 {
                    return String::from_utf16_lossy(&wide[..written as usize]);
                }
            }
        }
    }
    String::from_utf8_lossy(bytes).into_owned()
}

fn cancelled() -> AppError {
    AppError::new("tool_cancelled", "The command was cancelled", false)
}

fn timed_out() -> AppError {
    AppError::new(
        "terminal_timeout",
        "The command ran longer than 30 seconds and was stopped",
        false,
    )
}
