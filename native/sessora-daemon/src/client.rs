use std::fs;
use std::process::{Command, Stdio};
use std::time::Duration;

use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;

use sessora_core::config::{initialize, paths};
use sessora_core::error::{Result, SessoraError};
use sessora_core::types::Scope;
use sessora_core::util::issue_token;

pub struct DaemonClient {
    pub home: String,
    pub scope: Scope,
    stream: Option<UnixStream>,
    counter: u64,
}

impl DaemonClient {
    pub fn new(home: Option<&str>, scope: Scope) -> Self {
        Self {
            home: paths(home).home,
            scope,
            stream: None,
            counter: 0,
        }
    }

    pub async fn connect(&mut self, autostart: bool) -> Result<()> {
        if self.stream.is_some() {
            return Ok(());
        }
        let p = paths(Some(&self.home));
        let mut launched = false;
        for _ in 0..600 {
            match UnixStream::connect(&p.socket).await {
                Ok(s) => {
                    self.stream = Some(s);
                    return Ok(());
                }
                Err(e)
                    if autostart
                        && matches!(
                            e.kind(),
                            std::io::ErrorKind::NotFound
                                | std::io::ErrorKind::ConnectionRefused
                                | std::io::ErrorKind::Other
                        ) =>
                {
                    if !launched {
                        initialize(Some(&self.home))?;
                        let exe = std::env::current_exe()
                            .map_err(|err| SessoraError::new("DAEMON_START_FAILED", err.to_string()))?;
                        let exe = fs::canonicalize(&exe).unwrap_or(exe);
                        let mut cmd = Command::new(exe);
                        cmd.args(["daemon", "run", "--home", &self.home])
                            .stdin(Stdio::null())
                            .stdout(Stdio::null())
                            .stderr(Stdio::null());
                        #[cfg(unix)]
                        {
                            use std::os::unix::process::CommandExt;
                            unsafe {
                                cmd.pre_exec(|| {
                                    libc_setsid();
                                    Ok(())
                                });
                            }
                        }
                        let _ = cmd.spawn();
                        launched = true;
                    }
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
                Err(e) => {
                    return Err(SessoraError::new("DISCONNECTED", format!("Daemon connection failed: {e}")));
                }
            }
        }
        Err(SessoraError::new(
            "DAEMON_START_FAILED",
            "Daemon did not become ready; run sessora daemon run for diagnostics",
        ))
    }

    pub async fn call(&mut self, method: &str, params: Value, autostart: bool) -> Result<Value> {
        self.connect(autostart).await?;
        self.counter += 1;
        let id = self.counter;
        let secret = fs::read_to_string(paths(Some(&self.home)).secret)
            .map_err(|e| SessoraError::new("UNAUTHORIZED", format!("Missing auth.key: {e}")))?;
        let auth = issue_token(&secret, &self.scope);
        let req = json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
            "auth": auth,
        });
        let mut line = serde_json::to_string(&req).unwrap_or_default();
        line.push('\n');

        let stream = self.stream.as_mut().unwrap();
        let fut = async {
            stream
                .write_all(line.as_bytes())
                .await
                .map_err(|e| SessoraError::new("DISCONNECTED", e.to_string()))?;
            let mut reader = BufReader::new(stream);
            let mut resp_line = String::new();
            let n = reader
                .read_line(&mut resp_line)
                .await
                .map_err(|e| SessoraError::new("DISCONNECTED", e.to_string()))?;
            if n == 0 || resp_line.len() > 2 * 1024 * 1024 {
                return Err(SessoraError::new("DISCONNECTED", "Daemon disconnected or exceeded budget"));
            }
            let resp: Value = serde_json::from_str(&resp_line)
                .map_err(|_| SessoraError::new("DISCONNECTED", "Malformed daemon response"))?;
            if let Some(err) = resp.get("error").filter(|v| !v.is_null()) {
                let code = err["data"]["code"]
                    .as_str()
                    .map(str::to_string)
                    .unwrap_or_else(|| err["code"].to_string());
                let msg = err["message"].as_str().unwrap_or("Daemon RPC failed");
                return Err(SessoraError::new(code, msg));
            }
            Ok(resp["result"].clone())
        };

        let res = tokio::time::timeout(Duration::from_secs(30), fut)
            .await
            .map_err(|_| SessoraError::new("TIMEOUT", "Daemon request exceeded 30 seconds"))?;
        if res.is_err() {
            self.stream = None;
        }
        res
    }
}

#[cfg(unix)]
unsafe fn libc_setsid() {
    extern "C" {
        fn setsid() -> i32;
    }
    setsid();
}
