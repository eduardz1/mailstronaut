//! The child process that evaluates a configuration file, and how it answers.
use core::{error::Error, str::from_utf8};
use std::fs::OpenOptions;
use std::io::{self, Read as _, Write};
use std::panic::set_hook;
use std::process::ExitCode;

use rustix::process::{Resource, Rlimit, setrlimit};
use rustix::stdio::dup2_stderr;
use serde::{Deserialize, Serialize};

use super::{Config, MAX_SOURCE_BYTES};

/// Maximum encoded response size in bytes.
pub const MAX_RESPONSE_BYTES: usize = 1024 * 1024;

/// Typed response on the private child protocol.
#[derive(Deserialize, Serialize)]
#[non_exhaustive]
pub enum Response {
    /// A successfully evaluated and validated configuration.
    Success(Box<Config>),
    /// Plain evaluated data, before schema defaults, for reconciling declarations.
    Raw(serde_json::Value),
    /// The source or expanded configuration was rejected, for this reason.
    Rejected(String),
}

impl core::fmt::Debug for Response {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(match self {
            Self::Success(_) => "Success([configuration])",
            Self::Raw(_) => "Raw([redacted])",
            Self::Rejected(_) => "Rejected",
        })
    }
}

/// Run only in the dedicated evaluator child before GUI initialization.
///
/// Failure to impose limits, read input, serialize, or write the response exits
/// unsuccessfully. Source and evaluator diagnostics are never emitted.
#[must_use = "Return this status from the evaluator child."]
pub fn run() -> ExitCode {
    run_mode(false)
}

/// As [`run`], but return the evaluated data without applying the schema.
#[must_use = "Return this status from the evaluator child."]
pub fn run_raw() -> ExitCode {
    run_mode(true)
}

fn run_mode(raw: bool) -> ExitCode {
    set_hook(Box::new(|_| {}));
    if run_inner(raw).is_ok() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// Impose limits and process one request.
fn run_inner(raw: bool) -> Result<(), Box<dyn Error>> {
    // Snix builtins.trace writes untrusted values to stderr. Discard them.
    let sink = OpenOptions::new().write(true).open("/dev/null")?;
    dup2_stderr(&sink)?;
    setrlimit(
        Resource::As,
        Rlimit {
            current: Some(1024 * 1024 * 1024),
            maximum: Some(1024 * 1024 * 1024),
        },
    )?;
    setrlimit(
        Resource::Cpu,
        Rlimit {
            current: Some(2),
            maximum: Some(3),
        },
    )?;
    setrlimit(
        Resource::Core,
        Rlimit {
            current: Some(0),
            maximum: Some(0),
        },
    )?;
    let mut source = Vec::new();
    io::stdin()
        .lock()
        .take(u64::try_from(MAX_SOURCE_BYTES + 1)?)
        .read_to_end(&mut source)?;
    let response = if raw {
        evaluate_raw(&source)
    } else {
        evaluate(&source)
    };
    let encoded = encode(&response)?;
    io::stdout().lock().write_all(&encoded)?;
    Ok(())
}

/// Evaluate only UTF-8 input and redact errors.
fn evaluate(source: &[u8]) -> Response {
    let text = match text(source) {
        Ok(text) => text,
        Err(reason) => return Response::Rejected(reason),
    };
    let config = match snix_serde::from_str::<Config>(text) {
        Ok(config) => config,
        Err(error) => return Response::Rejected(reason(&error)),
    };
    if let Some(problem) = config.validate().first() {
        return Response::Rejected(problem.to_string());
    }
    Response::Success(Box::new(config))
}

/// Evaluate only UTF-8 input to plain data, redacting errors.
fn evaluate_raw(source: &[u8]) -> Response {
    let data = text(source).and_then(crate::native::raw_data);
    data.map_or_else(Response::Rejected, Response::Raw)
}

fn text(source: &[u8]) -> Result<&str, String> {
    if source.len() > MAX_SOURCE_BYTES {
        return Err("it is too long".into());
    }
    from_utf8(source).map_err(|_| "it is not UTF-8 text".into())
}

/// What is wrong, in words that name lines and settings and never repeat a value.
pub(crate) fn reason(error: &snix_serde::Error) -> String {
    use snix_serde::Error as E;
    match error {
        // The evaluator shows the place as `--> [code]:3:16`, with the line itself below it.
        E::NixErrors { errors } => errors
            .first()
            .and_then(|error| {
                let shown = error.fancy_format_str();
                shown.lines().find_map(|line| {
                    let place = line.trim_start().strip_prefix("--> ")?;
                    place.split(':').nth(1)?.parse::<usize>().ok()
                })
            })
            .map_or_else(
                || "it could not be evaluated".into(),
                |line| format!("there is a mistake on line {line}"),
            ),
        E::Deserialization(text) => misfit(text),
        E::UnexpectedType { expected, got } => {
            format!("a setting has a value of the kind {got}, not {expected}")
        }
        E::IntegerConversion { .. } => "a number is too large or too small".into(),
        _ => "a setting has a value that is not possible".into(),
    }
}

/// What does not fit the settings, from what Serde says of it.
pub(crate) fn misfit(text: &str) -> String {
    let quoted = || text.split('`').nth(1);
    if text.starts_with("unknown field") {
        return quoted().map_or_else(
            || "it has a setting that does not exist".into(),
            |name| format!("there is no setting called {name}"),
        );
    }
    if text.starts_with("missing field") {
        return quoted().map_or_else(
            || "a setting is missing".into(),
            |name| format!("{name} is missing"),
        );
    }
    text.rsplit_once("expected ").map_or_else(
        || "a setting has a value that is not possible".into(),
        |(_, expected)| format!("a setting has a value other than {expected}"),
    )
}

/// A writer which refuses an entire write once the byte limit would be exceeded.
struct BoundedWriter {
    /// Buffered wire bytes.
    bytes: Vec<u8>,
    /// Whether a write crossed the limit.
    exceeded: bool,
}

impl Write for BoundedWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if buf.len() > MAX_RESPONSE_BYTES.saturating_sub(self.bytes.len()) {
            self.exceeded = true;
            return Err(io::Error::other("response size limit"));
        }
        self.bytes.extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Encode within the cap or substitute a rejection.
fn encode(response: &Response) -> Result<Vec<u8>, serde_json::Error> {
    let mut writer = BoundedWriter {
        bytes: Vec::new(),
        exceeded: false,
    };
    let result = serde_json::to_writer(&mut writer, response);
    if writer.exceeded {
        return serde_json::to_vec(&Response::Rejected("it becomes too long".into()));
    }
    result?;
    Ok(writer.bytes)
}

#[cfg(test)]
#[expect(
    clippy::unwrap_used,
    reason = "Synthetic tests assert directly on encoded fixtures."
)]
mod tests {
    use super::*;

    #[test]
    fn raw_responses_never_print_source_values_in_debug() {
        let response = evaluate_raw(b"{ password = \"synthetic-raw-secret\"; }");
        assert!(matches!(&response, Response::Raw(_)));
        assert_eq!(format!("{response:?}"), "Raw([redacted])");
    }

    #[test]
    fn typed_responses_and_rejection() {
        let response = evaluate(b"{ schemaVersion = 1; }");
        let bytes = encode(&response).unwrap();
        assert!(matches!(
            serde_json::from_slice::<Response>(&bytes).unwrap(),
            Response::Success(_)
        ));
        for source in [
            b"{ schemaVersion = 2; }".as_slice(),
            b"\xff",
            b"{ schemaVersion = builtins.readFile /etc/passwd; }",
        ] {
            let bytes = encode(&evaluate(source)).unwrap();
            assert!(matches!(
                serde_json::from_slice::<Response>(&bytes).unwrap(),
                Response::Rejected(_)
            ));
        }
        assert!(matches!(
            evaluate(&vec![b' '; MAX_SOURCE_BYTES + 1]),
            Response::Rejected(_)
        ));
    }

    #[test]
    fn a_refusal_names_the_line_or_the_setting_and_no_value() {
        for (source, expected) in [
            (
                "{\n  schemaVersion = 1;\n  appearance = ;\n}",
                "there is a mistake on line 3",
            ),
            (
                "{ schemaVersion = 1; nope = 1; }",
                "there is no setting called nope",
            ),
            ("{ }", "schemaVersion is missing"),
            (
                "{ schemaVersion = 1; appearance = \"secret\"; }",
                "a setting has a value other than one of `system`, `light`, `dark`",
            ),
            (
                "{ schemaVersion = \"secret\"; }",
                "a setting has a value of the kind string, not integer",
            ),
            (
                "{ schemaVersion = 1; sync.pollSeconds = 1; }",
                "sync.pollSeconds",
            ),
        ] {
            let Response::Rejected(reason) = evaluate(source.as_bytes()) else {
                panic!("accepted {source}");
            };
            assert!(reason.starts_with(expected), "{source}: {reason}");
            assert!(!reason.contains("secret"), "{reason}");
        }
    }

    #[test]
    fn oversized_expansion_is_rejected() {
        let response = evaluate(b"let s = builtins.concatStringsSep \"\" (builtins.genList (_: \"0123456789\") 110000); in { schemaVersion = 1; spelling.dictionaries = [ s ]; }");
        assert!(matches!(response, Response::Success(_)));
        let bytes = encode(&response).unwrap();
        assert!(bytes.len() <= MAX_RESPONSE_BYTES);
        assert!(matches!(
            serde_json::from_slice::<Response>(&bytes).unwrap(),
            Response::Rejected(_)
        ));
    }
}
