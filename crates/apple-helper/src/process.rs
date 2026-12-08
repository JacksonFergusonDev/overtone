//! A running helper in `serve` mode: one JSON request line in, one response
//! line out, in order.

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::thread;
use std::time::Duration;

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::HelperError;

/// A helper process answering requests. Dropping it ends the process.
///
/// Requests run one at a time. For parallel work, start more processes;
/// each one loads the framework's models once, so keep a process for a
/// whole batch rather than one per file.
pub struct HelperProcess {
    path: PathBuf,
    child: Child,
    stdin: Option<ChildStdin>,
    lines: Receiver<std::io::Result<String>>,
    next_id: u64,
}

impl HelperProcess {
    /// Starts the helper at `path` in `serve` mode.
    pub fn spawn(path: &Path) -> Result<Self, HelperError> {
        let mut child = Command::new(path)
            .arg("serve")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            // Frameworks log to stderr; nothing there is part of the protocol.
            .stderr(Stdio::null())
            .spawn()
            .map_err(|source| HelperError::Spawn {
                path: path.to_path_buf(),
                source,
            })?;
        let stdin = child.stdin.take();
        let stdout = child.stdout.take().ok_or(HelperError::Exited)?;
        let (sender, lines) = mpsc::channel();
        thread::Builder::new()
            .name("apple-helper-reader".into())
            .spawn(move || {
                for line in BufReader::new(stdout).lines() {
                    if sender.send(line).is_err() {
                        break;
                    }
                }
            })?;
        Ok(Self {
            path: path.to_path_buf(),
            child,
            stdin,
            lines,
            next_id: 1,
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Sends `command` with `params` and waits up to `timeout` for the
    /// result. A timeout ends the process, so later requests fail with
    /// [`HelperError::Exited`]; start a new one.
    pub fn request<P: Serialize, R: DeserializeOwned>(
        &mut self,
        command: &str,
        params: &P,
        timeout: Duration,
    ) -> Result<R, HelperError> {
        let id = self.next_id;
        self.next_id += 1;
        let line = serde_json::to_string(&serde_json::json!({
            "id": id,
            "command": command,
            "params": params,
        }))
        .map_err(|e| HelperError::Protocol(e.to_string()))?;
        let stdin = self.stdin.as_mut().ok_or(HelperError::Exited)?;
        if writeln!(stdin, "{line}")
            .and_then(|()| stdin.flush())
            .is_err()
        {
            return Err(HelperError::Exited);
        }
        let response = match self.lines.recv_timeout(timeout) {
            Ok(Ok(line)) => line,
            Ok(Err(e)) => return Err(HelperError::Io(e)),
            Err(RecvTimeoutError::Timeout) => {
                self.kill();
                return Err(HelperError::TimedOut(timeout.as_secs()));
            }
            Err(RecvTimeoutError::Disconnected) => return Err(HelperError::Exited),
        };
        parse_response(&response, id)
    }

    fn kill(&mut self) {
        self.stdin = None;
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Drop for HelperProcess {
    fn drop(&mut self) {
        // Closing stdin ends `serve` cleanly; kill in case it's mid-request.
        self.kill();
    }
}

pub(crate) fn parse_response<R: DeserializeOwned>(line: &str, id: u64) -> Result<R, HelperError> {
    let mut value: Value =
        serde_json::from_str(line).map_err(|e| HelperError::Protocol(e.to_string()))?;
    if let Some(error) = value.get("error") {
        return Err(HelperError::Command {
            code: error["code"].as_str().unwrap_or("failed").to_owned(),
            message: error["message"].as_str().unwrap_or("failed").to_owned(),
        });
    }
    if value.get("id").and_then(Value::as_u64) != Some(id) {
        return Err(HelperError::Protocol(format!(
            "expected the answer to request {id}"
        )));
    }
    let result = value
        .get_mut("result")
        .map(Value::take)
        .ok_or_else(|| HelperError::Protocol("no result".into()))?;
    serde_json::from_value(result).map_err(|e| HelperError::Protocol(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_a_result() {
        let n: u32 = parse_response(r#"{"id":3,"result":42}"#, 3).unwrap();
        assert_eq!(n, 42);
    }

    #[test]
    fn reports_the_helpers_error() {
        let err = parse_response::<Value>(
            r#"{"id":3,"error":{"code":"notFound","message":"can't read /a"}}"#,
            3,
        )
        .unwrap_err();
        assert_eq!(err.command_code(), Some("notFound"));
        assert_eq!(err.to_string(), "can't read /a");
    }

    #[test]
    fn rejects_a_mismatched_id_or_garbage() {
        assert!(matches!(
            parse_response::<Value>(r#"{"id":2,"result":1}"#, 3),
            Err(HelperError::Protocol(_))
        ));
        assert!(matches!(
            parse_response::<Value>("not json", 3),
            Err(HelperError::Protocol(_))
        ));
    }

    /// A shell script stands in for the helper, so the process plumbing is
    /// tested without Swift.
    #[cfg(unix)]
    #[test]
    fn talks_to_a_process_and_times_out() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("fake-helper");
        std::fs::write(
            &script,
            "#!/bin/sh\nread line\necho '{\"id\":1,\"result\":{\"ok\":true}}'\nread line\nsleep 30\n",
        )
        .unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        let mut helper = HelperProcess::spawn(&script).unwrap();
        let answer: Value = helper
            .request("x", &serde_json::json!({}), Duration::from_secs(10))
            .unwrap();
        assert_eq!(answer["ok"], true);
        let late =
            helper.request::<_, Value>("x", &serde_json::json!({}), Duration::from_millis(200));
        assert!(matches!(late, Err(HelperError::TimedOut(_))));
        let after = helper.request::<_, Value>("x", &serde_json::json!({}), Duration::from_secs(1));
        assert!(matches!(after, Err(HelperError::Exited)));
    }
}
