//! Runs the child process that evaluates a configuration, with limits on what it may use.

use core::{error::Error as ErrorTrait, fmt, time::Duration};
use std::{
    os::unix::process::ExitStatusExt as _,
    path::Path,
    process::{ExitStatus, Stdio},
};

use rustix::process::Signal;
use tokio::{
    io::{AsyncReadExt as _, AsyncWriteExt as _},
    process::{Child, Command},
    time,
};
use tokio_util::sync::CancellationToken;

use crate::{Config, MAX_SOURCE_BYTES, helper};

/// Wall time for the complete exchange, including pipe writes and process exit. What computes without
/// end is stopped after two seconds of work; a computer that is busy may take longer to do those.
pub const EVALUATION_TIMEOUT: Duration = Duration::from_secs(10);

/// Redacted failures: no source, evaluator diagnostics or configuration values.
#[derive(Clone, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum EvaluationError {
    /// Cancellation was requested; the child was killed and waited for.
    Cancelled,
    /// The internal response could not be decoded.
    InvalidResponse,
    /// Spawning requires an absolute path to this installed executable.
    RelativeExecutable,
    /// Evaluation or schema validation rejected the source, for this reason. It names lines and
    /// settings, never a value.
    Rejected(String),
    /// Source exceeded the documented input limit.
    SourceTooLarge,
    /// The operating system could not start the helper.
    Spawn,
    /// The helper reached its CPU or wall-time limit and was reaped.
    TimedOut,
    /// Pipe I/O or process exit failed.
    Transport,
}

impl fmt::Display for EvaluationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Cancelled => "Reading the configuration was cancelled",
            Self::Rejected(reason) => {
                return write!(f, "The configuration cannot be used: {reason}");
            }
            Self::SourceTooLarge => "The configuration file is too long",
            Self::TimedOut => "Reading the configuration took too long",
            Self::RelativeExecutable | Self::Spawn | Self::InvalidResponse | Self::Transport => {
                "The configuration could not be read"
            }
        })
    }
}

impl ErrorTrait for EvaluationError {}

/// Evaluate Nix in the limited helper without blocking the async runtime.
///
/// `executable` must be this application's absolute executable path. The child
/// receives only the internal flag, never source text in arguments. Stderr is
/// discarded; stdout is internal IPC. Explicit cancellation, timeouts and
/// transport errors all kill and reap the child before returning. Aborting the
/// calling task uses Tokio's kill-on-drop fallback; prefer the cancellation token
/// so cleanup can be awaited. The caller must keep Tokio's process driver alive.
///
/// # Errors
/// Returns a redacted error for oversized input, cancellation, timeout, process
/// failure, invalid IPC or rejected configuration. No host Nix is invoked.
pub async fn evaluate(
    executable: &Path,
    source: &str,
    cancellation: &CancellationToken,
) -> Result<Config, EvaluationError> {
    match run(
        executable,
        "--internal-evaluate-config",
        source,
        cancellation,
    )
    .await?
    {
        helper::Response::Success(config) => {
            if let Some(problem) = config.validate().first() {
                return Err(EvaluationError::Rejected(problem.to_string()));
            }
            Ok(*config)
        }
        helper::Response::Rejected(reason) => Err(EvaluationError::Rejected(reason)),
        helper::Response::Raw(_) => Err(EvaluationError::InvalidResponse),
    }
}

/// Evaluate Nix to plain data, before schema defaults are applied, in the same
/// limited helper. Reconciling declarations needs to see what was actually declared.
///
/// # Errors
/// As [`evaluate`], except that no schema validation has happened yet.
pub async fn evaluate_raw(
    executable: &Path,
    source: &str,
    cancellation: &CancellationToken,
) -> Result<serde_json::Value, EvaluationError> {
    match run(executable, "--internal-evaluate-raw", source, cancellation).await? {
        helper::Response::Raw(value) => Ok(value),
        helper::Response::Rejected(reason) => Err(EvaluationError::Rejected(reason)),
        helper::Response::Success(_) => Err(EvaluationError::InvalidResponse),
    }
}

async fn run(
    executable: &Path,
    flag: &str,
    source: &str,
    cancellation: &CancellationToken,
) -> Result<helper::Response, EvaluationError> {
    if source.len() > MAX_SOURCE_BYTES {
        return Err(EvaluationError::SourceTooLarge);
    }
    if !executable.is_absolute() {
        return Err(EvaluationError::RelativeExecutable);
    }
    if cancellation.is_cancelled() {
        return Err(EvaluationError::Cancelled);
    }
    let mut child = Command::new(executable)
        .arg(flag)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|_| EvaluationError::Spawn)?;
    let result = cancellation
        .run_until_cancelled(time::timeout(
            EVALUATION_TIMEOUT,
            exchange(&mut child, source),
        ))
        .await
        .map_or(Err(EvaluationError::Cancelled), |response| {
            response.unwrap_or(Err(EvaluationError::TimedOut))
        });
    if result.is_err() {
        // kill() also waits on Unix. An already reaped child is harmless here.
        let _cleanup = child.kill().await;
        let _reaped = child.wait().await;
    }
    result
}

/// Exchange data concurrently so neither pipe can deadlock the parent.
async fn exchange(child: &mut Child, source: &str) -> Result<helper::Response, EvaluationError> {
    let mut input = child.stdin.take().ok_or(EvaluationError::Transport)?;
    let output = child.stdout.take().ok_or(EvaluationError::Transport)?;
    let limit = u64::try_from(helper::MAX_RESPONSE_BYTES)
        .map_err(|_| EvaluationError::Transport)?
        .saturating_add(1);
    let write = async move {
        input
            .write_all(source.as_bytes())
            .await
            .map_err(|_| EvaluationError::Transport)?;
        input
            .shutdown()
            .await
            .map_err(|_| EvaluationError::Transport)?;
        drop(input);
        Ok(())
    };
    let read = async move {
        let mut bytes = Vec::new();
        output
            .take(limit)
            .read_to_end(&mut bytes)
            .await
            .map_err(|_| EvaluationError::Transport)?;
        if bytes.len() > helper::MAX_RESPONSE_BYTES {
            return Err(EvaluationError::InvalidResponse);
        }
        Ok(bytes)
    };
    let wait = async {
        let status = child.wait().await.map_err(|_| EvaluationError::Transport)?;
        check_exit(status)
    };
    let ((), bytes, ()) = tokio::try_join!(write, read, wait)?;
    serde_json::from_slice(&bytes).map_err(|_| EvaluationError::InvalidResponse)
}

fn check_exit(status: ExitStatus) -> Result<(), EvaluationError> {
    if status.success() {
        Ok(())
    } else if status.signal() == Some(Signal::XCPU.as_raw()) {
        Err(EvaluationError::TimedOut)
    } else {
        Err(EvaluationError::Transport)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cpu_limit_signal_reports_a_timeout_and_other_failed_exits_report_transport() {
        let cpu_limit = Signal::XCPU.as_raw();
        assert_eq!(
            check_exit(ExitStatus::from_raw(cpu_limit)),
            Err(EvaluationError::TimedOut)
        );
        assert_eq!(
            check_exit(ExitStatus::from_raw(Signal::TERM.as_raw())),
            Err(EvaluationError::Transport)
        );
        assert_eq!(
            check_exit(ExitStatus::from_raw(cpu_limit << 8)),
            Err(EvaluationError::Transport)
        );
        assert_eq!(check_exit(ExitStatus::from_raw(0)), Ok(()));
    }
}
