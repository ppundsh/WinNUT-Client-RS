use super::models::NutConfig;

use log::{error, info, warn};
use thiserror::Error;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;

/// Upper bounds so an unreachable host or a misbehaving server cannot hang the client:
/// connecting including the login, and one command including its whole response.
const CONNECT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);
const READ_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);
/// Limits of one [`NutClient::poll`] and the [`NutClient::keep_login`] after it, which together
/// have to end within 10 seconds. At the longest: a read, a reconnect ([`CONNECT_TIMEOUT`]) and a
/// second read. There is no login after a reconnect; without one, a read is followed by at most a
/// LOGIN or a LOGOUT.
const POLL_READ_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(2);
const LOGOUT_TIMEOUT: std::time::Duration = std::time::Duration::from_millis(500);
const LOGIN_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(2);
/// A login without an answer costs the connection, so it is not tried again right away.
const LOGIN_PAUSE: std::time::Duration = std::time::Duration::from_secs(60);
/// The error code of a rejected login is shown on the screen and written to the log.
const MAX_CODE_LEN: usize = 64;
/// A real UPS exposes a few hundred variables at most; refuse endless "lists".
const MAX_LIST_LINES: usize = 4096;
/// NUT lines are short; a single huge line is treated as a protocol error.
const MAX_LINE_BYTES: usize = 8192;
/// All lines of one response together; a UPS answers with a few KB.
const MAX_RESPONSE_BYTES: usize = 1024 * 1024;

#[derive(Error, Debug)]
pub enum NutError {
    #[error("IO error: {0}")]
    Io(#[from] std::io::Error),
    #[error("Connection failed")]
    ConnectionFailed,
    #[error("Authentication failed")]
    AuthFailed,
    #[error("Command failed: {0}")]
    CommandFailed(String),
}

/// Whether the server knows this computer to depend on the UPS: it then waits for it before a
/// forced shutdown.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(tag = "kind", content = "detail", rename_all = "camelCase")]
pub enum LoginState {
    /// Not wanted.
    Off,
    /// No user name or no password.
    NoCredentials,
    /// To be tried at a later reading.
    Waiting,
    LoggedIn,
    /// The server refused, with this NUT error code.
    Rejected(String),
    /// No usable answer to the login.
    NoAnswer,
}

/// The answer to the one login a connection gets.
enum Login {
    /// To this UPS.
    Accepted(String),
    Rejected(String),
}

/// What ends together with the connection, so that none of it can outlive it.
struct Connection {
    stream: BufReader<TcpStream>,
    login: Option<Login>,
}

pub struct NutClient {
    config: NutConfig,
    connection: Option<Connection>,
    /// The last [`Self::poll`] had to reconnect.
    reconnected: bool,
    /// No login before this time, see [`LOGIN_PAUSE`].
    login_paused_until: Option<std::time::Instant>,
}

impl NutClient {
    pub fn new(config: NutConfig) -> Self {
        Self {
            config,
            connection: None,
            reconnected: false,
            login_paused_until: None,
        }
    }

    /// Names the UPS that is read with these settings, without the credentials.
    pub fn source(&self, ups_name: &str) -> String {
        format!("{}:{} {}", self.config.host, self.config.port, ups_name.trim())
    }

    /// Connects and sends the credentials. A failed attempt leaves no connection behind.
    pub async fn connect(&mut self) -> Result<(), NutError> {
        self.connection = None;
        let result = tokio::time::timeout(CONNECT_TIMEOUT, self.open()).await;
        let result = result.unwrap_or_else(|_| {
            Err(NutError::Io(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                format!(
                    "connection to {}:{} timed out",
                    self.config.host, self.config.port
                ),
            )))
        });
        if result.is_err() {
            self.connection = None;
        }
        result
    }

    async fn open(&mut self) -> Result<(), NutError> {
        let addr = format!("{}:{}", self.config.host, self.config.port);
        let stream = TcpStream::connect(&addr).await?;
        let _ = stream.set_nodelay(true);
        // Wrap the stream in a buffered reader for efficient line-by-line reading
        self.connection = Some(Connection {
            stream: BufReader::new(stream),
            login: None,
        });

        // Empty fields from the settings form mean "no authentication".
        let username = self.config.username.clone().filter(|u| !u.trim().is_empty());
        let password = self.config.password.clone().filter(|p| !p.is_empty());
        if let Some(username) = username {
            let resp = self.send_cmd(&format!("USERNAME {}", quote_arg(&username)?)).await?;
            if let Some(code) = super::parser::error_code(&resp) {
                return Err(NutError::CommandFailed(format!("USERNAME: {code}")));
            }
            if let Some(password) = password {
                let resp = self.send_cmd(&format!("PASSWORD {}", quote_arg(&password)?)).await?;
                if let Some(code) = super::parser::error_code(&resp) {
                    return Err(NutError::CommandFailed(format!("PASSWORD: {code}")));
                }
            }
        }

        Ok(())
    }

    pub async fn disconnect(&mut self) -> Result<(), NutError> {
        if let Some(Connection { mut stream, .. }) = self.connection.take() {
            let _ = tokio::time::timeout(LOGOUT_TIMEOUT, async {
                let _ = stream.write_all(b"LOGOUT\n").await;
                let _ = stream.shutdown().await;
            })
            .await;
        }
        Ok(())
    }

    /// Reads the UPS for the background polling, reconnecting once if the read fails.
    pub async fn poll(&mut self, ups_name: &str) -> Result<super::models::UpsData, String> {
        self.reconnected = false;
        // Without a connection, for example after a logout, there is nothing to read from and
        // nothing to warn about.
        let e = if self.connection.is_none() {
            NutError::ConnectionFailed
        } else {
            // Add timeout to prevent locking for too long
            let read = tokio::time::timeout(POLL_READ_TIMEOUT, self.get_ups_data(ups_name));
            let e = match read.await {
                Ok(Ok(data)) => return Ok(data),
                Ok(Err(e)) => e,
                Err(_) => return Err(timed_out()),
            };
            warn!("Watchdog: Failed to get data: {}", e);
            e
        };

        // Attempt reconnect logic
        self.reconnected = true;
        if let Err(re_err) = self.connect().await {
            error!("Watchdog: Reconnect failed: {}", re_err);
            return Err(format!("Disconnected: {}", e));
        }
        info!("Watchdog: Reconnected.");

        // Retry once
        match tokio::time::timeout(POLL_READ_TIMEOUT, self.get_ups_data(ups_name)).await {
            Ok(Ok(data)) => Ok(data),
            Ok(Err(_)) => Err(format!("Fetch failed after reconnect: {}", e)),
            Err(_) => {
                timed_out();
                Err(format!("Fetch failed after reconnect: {}", e))
            }
        }
    }

    /// Keeps the connection logged in to `ups_name` if `wanted`, and logged out if not. To be
    /// called after a successful [`Self::poll`].
    pub async fn keep_login(&mut self, ups_name: &str, wanted: bool) -> LoginState {
        let ups_name = ups_name.trim();
        let has_credentials = self
            .config
            .username
            .as_deref()
            .is_some_and(|u| !u.trim().is_empty())
            && self.config.password.as_deref().is_some_and(|p| !p.is_empty());
        let login = self.connection.as_ref().and_then(|c| c.login.as_ref());

        if !wanted || !has_credentials {
            // upsd has no command to log out only: the connection has to end.
            if matches!(login, Some(Login::Accepted(_))) {
                let _ = self.disconnect().await;
            }
            return if wanted {
                LoginState::NoCredentials
            } else {
                LoginState::Off
            };
        }
        match login {
            Some(Login::Accepted(ups)) if ups == ups_name => return LoginState::LoggedIn,
            Some(Login::Accepted(_)) => {
                let _ = self.disconnect().await;
                return LoginState::Waiting;
            }
            Some(Login::Rejected(code)) => return LoginState::Rejected(code.clone()),
            None => {}
        }
        if self
            .login_paused_until
            .is_some_and(|until| std::time::Instant::now() < until)
        {
            return LoginState::NoAnswer;
        }
        // A reconnect has used up the time this reading may take.
        if self.reconnected || self.connection.is_none() {
            return LoginState::Waiting;
        }
        self.log_in(ups_name).await
    }

    async fn log_in(&mut self, ups_name: &str) -> LoginState {
        let cmd = format!("LOGIN {ups_name}");
        let response = tokio::time::timeout(LOGIN_TIMEOUT, self.send_cmd(&cmd)).await;
        let answer = match response {
            Ok(Ok(line)) if line.ends_with('\n') && line.trim_end_matches(['\r', '\n']) == "OK" => {
                Some(Login::Accepted(ups_name.to_string()))
            }
            Ok(Ok(line)) => super::parser::error_code(&line).map(|c| Login::Rejected(safe_code(c))),
            _ => None,
        };
        let (Some(answer), Some(connection)) = (answer, self.connection.as_mut()) else {
            // After an unknown answer, more of it may follow and would be taken for the next
            // command's. Without an answer in time, the connection is gone already.
            self.connection = None;
            self.login_paused_until = Some(std::time::Instant::now() + LOGIN_PAUSE);
            return LoginState::NoAnswer;
        };
        let state = match &answer {
            Login::Accepted(_) => LoginState::LoggedIn,
            Login::Rejected(code) => LoginState::Rejected(code.clone()),
        };
        connection.login = Some(answer);
        state
    }

    /// Sends a command to the NUT server and reads the response.
    /// This function acts intelligently based on the command content.
    /// If the response implies a list (e.g. `BEGIN LIST`), it reads until `END LIST`.
    ///
    /// The connection is kept only after a whole response, `ERR ...` included. An error or a
    /// cancelled call drops it, so that an unread rest is not taken for the next response.
    pub async fn send_cmd(&mut self, cmd: &str) -> Result<String, NutError> {
        if self.connection.is_none() {
            return Err(NutError::ConnectionFailed);
        }

        // A CR/LF inside a command would let a field value inject a second command.
        if cmd.contains(['\r', '\n', '\0']) {
            return Err(NutError::CommandFailed("invalid characters in command".into()));
        }
        // Held here until the response is complete.
        let mut connection = self.connection.take().ok_or(NutError::ConnectionFailed)?;
        let exchange = Self::exchange(&mut connection.stream, cmd);
        let response = tokio::time::timeout(READ_TIMEOUT, exchange)
            .await
            .map_err(|_| {
                NutError::Io(std::io::Error::new(
                    std::io::ErrorKind::TimedOut,
                    "NUT server read timed out",
                ))
            })??;
        self.connection = Some(connection);
        Ok(response)
    }

    /// Writes a command and reads its whole response. The caller limits the time.
    async fn exchange(reader: &mut BufReader<TcpStream>, cmd: &str) -> Result<String, NutError> {
        let cmd_with_newline = format!("{cmd}\n");
        reader.write_all(cmd_with_newline.as_bytes()).await?;
        reader.flush().await?;

        let mut response = String::new();
        let mut line = String::new();

        // 1. Read the first line to determine response type
        let bytes_read = read_line_limited(reader, &mut line).await?;
        if bytes_read == 0 {
            return Err(NutError::ConnectionFailed); // EOF
        }

        response.push_str(&line);

        // 2. Check if this is a multi-line list response
        // NUT protocol lists start with "BEGIN LIST ..."
        if line.starts_with("BEGIN LIST") {
            let mut lines = 0usize;
            loop {
                line.clear();
                lines += 1;
                if lines > MAX_LIST_LINES {
                    return Err(NutError::CommandFailed("list response too long".into()));
                }
                let n = read_line_limited(reader, &mut line).await?;
                if n == 0 {
                    return Err(NutError::ConnectionFailed); // EOF inside the list
                }
                response.push_str(&line);
                if response.len() > MAX_RESPONSE_BYTES {
                    return Err(NutError::CommandFailed("response too long".into()));
                }
                if line.starts_with("END LIST") {
                    break;
                }
            }
        }
        // Note: Some errors might be multi-line in rare cases, but standard NUT is mostly single line
        // or strictly enveloped lists. We stick to this robust envelope check.

        Ok(response)
    }

    pub async fn get_ups_data(
        &mut self,
        ups_name: &str,
    ) -> Result<super::models::UpsData, NutError> {
        let ups_name = ups_name.trim();
        if ups_name.is_empty() {
            return Err(NutError::CommandFailed("UPS name is empty".into()));
        }
        let cmd = format!("LIST VAR {ups_name}");
        let response = self.send_cmd(&cmd).await?;
        if let Some(code) = super::parser::error_code(&response) {
            // e.g. UNKNOWN-UPS, ACCESS-DENIED, DATA-STALE, DRIVER-NOT-CONNECTED
            return Err(NutError::CommandFailed(code));
        }
        let data = super::parser::parse_list_vars(&response, ups_name);
        if data.status.is_empty() {
            return Err(NutError::CommandFailed(format!(
                "no ups.status in LIST VAR {ups_name} response"
            )));
        }
        Ok(data)
    }

    pub async fn list_ups_names(&mut self) -> Result<Vec<String>, NutError> {
        let response = self.send_cmd("LIST UPS").await?;
        let mut names = Vec::new();
        for line in response.lines() {
            if line.starts_with("UPS ") {
                // Format: UPS <name> "<description>"
                let parts: Vec<&str> = line.splitn(3, ' ').collect();
                if parts.len() >= 2 {
                    names.push(parts[1].to_string());
                }
            }
        }
        Ok(names)
    }

    pub async fn list_ups_commands(&mut self, ups_name: &str) -> Result<Vec<String>, NutError> {
        self.ensure_connected().await?;
        let response = self.send_cmd(&format!("LIST CMD {ups_name}")).await?;
        let mut cmds = Vec::new();
        for line in response.lines() {
            if line.starts_with("CMD ") {
                // Format: CMD <ups> <command>
                let parts: Vec<&str> = line.splitn(3, ' ').collect();
                if parts.len() >= 3 {
                    cmds.push(parts[2].to_string());
                }
            }
        }
        Ok(cmds)
    }

    pub async fn run_instant_cmd(&mut self, ups_name: &str, cmd: &str) -> Result<(), NutError> {
        // Only before the command: it must not be sent a second time.
        self.ensure_connected().await?;
        let resp = self.send_cmd(&format!("INSTCMD {ups_name} {cmd}")).await?;
        // NUT 2.8 may answer "OK TRACKING <id>" when command tracking is enabled.
        if resp.trim() == "OK" || resp.starts_with("OK ") {
            Ok(())
        } else {
            Err(NutError::CommandFailed(resp))
        }
    }

    /// Connects if there is no connection, for a command asked for between two polls.
    async fn ensure_connected(&mut self) -> Result<(), NutError> {
        if self.connection.is_none() {
            self.connect().await?;
        }
        Ok(())
    }

    /// Verifies the USERNAME / PASSWORD given at connect time.
    ///
    /// upsd answers OK to USERNAME and PASSWORD without checking them; credentials are only
    /// checked when they are used. `LOGIN <ups>` is the side-effect-free way to do that: it
    /// succeeds for users with an `upsmon` role and is undone right away with LOGOUT (which
    /// also closes the connection, so this must be the last call on this client).
    ///
    /// Returns `Ok(None)` when the server accepted the credentials, `Ok(Some(code))` with the
    /// NUT error code (e.g. ACCESS-DENIED, PASSWORD-REQUIRED) when it did not.
    pub async fn check_login(&mut self, ups_name: &str) -> Result<Option<String>, NutError> {
        let resp = self.send_cmd(&format!("LOGIN {}", ups_name.trim())).await?;
        if let Some(code) = super::parser::error_code(&resp) {
            return Ok(Some(code));
        }
        if let Some(Connection { mut stream, .. }) = self.connection.take() {
            let _ = stream.write_all(b"LOGOUT\n").await;
            let _ = stream.shutdown().await;
        }
        Ok(None)
    }
}

/// The connection went with the cancelled read, see [`NutClient::send_cmd`].
fn timed_out() -> String {
    error!("Watchdog: UPS data fetch timed out");
    "Timeout".to_string()
}

/// Takes over an error code from the server only if it looks like one.
fn safe_code(code: String) -> String {
    let allowed = |c: char| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '-';
    if (1..=MAX_CODE_LEN).contains(&code.len()) && code.chars().all(allowed) {
        code
    } else {
        "UNKNOWN".to_string()
    }
}

/// Quotes a protocol argument (NUT allows `"..."` with `\\` and `\"` escapes).
fn quote_arg(v: &str) -> Result<String, NutError> {
    if v.chars().any(|c| c.is_control()) {
        return Err(NutError::CommandFailed("invalid characters in credential".into()));
    }
    Ok(format!("\"{}\"", v.replace('\\', "\\\\").replace('"', "\\\"")))
}

/// Reads one line, taking at most one byte more than the limit (line end included).
async fn read_line_limited(
    reader: &mut BufReader<TcpStream>,
    line: &mut String,
) -> Result<usize, NutError> {
    // Bytes, not text: the limit may lie within a character.
    let mut bytes = Vec::new();
    let mut limited = reader.take(MAX_LINE_BYTES as u64 + 1);
    let n = limited.read_until(b'\n', &mut bytes).await?;
    if n > MAX_LINE_BYTES {
        return Err(NutError::CommandFailed("response line too long".into()));
    }
    let text = std::str::from_utf8(&bytes).map_err(|_| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "stream did not contain valid UTF-8",
        )
    })?;
    line.push_str(text);
    Ok(n)
}
