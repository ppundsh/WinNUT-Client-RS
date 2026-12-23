//! Staying logged in while monitoring, against a mock `upsd` that keeps track of the logins.
//!
//! As the real one, the mock checks the credentials only at `LOGIN`, allows one login per
//! connection and forgets it when the connection ends.
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Notify;
use ups_client_lib::nut::client::{LoginState, NutClient};
use ups_client_lib::nut::models::NutConfig;

/// How the mock answers a `LOGIN`.
#[derive(Clone, Copy)]
enum Answer {
    /// As `upsd` does.
    Check,
    Text(&'static str),
    Never,
    /// Accepts it, but only after this time.
    Late(Duration),
    /// Closes the connection.
    Close,
}

#[derive(Default)]
struct Log {
    connections: usize,
    attempts: usize,
    /// The UPS of every login that is in force.
    active: Vec<String>,
}

struct Server {
    port: u16,
    log: Arc<Mutex<Log>>,
    kick: Arc<Notify>,
}

impl Server {
    async fn start(answer: Answer) -> Server {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let server = Server {
            port: listener.local_addr().unwrap().port(),
            log: Arc::default(),
            kick: Arc::default(),
        };
        let (log, kick) = (server.log.clone(), server.kick.clone());
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                log.lock().unwrap().connections += 1;
                let (log, kick) = (log.clone(), kick.clone());
                tokio::spawn(async move {
                    let mut login = None;
                    tokio::select! {
                        () = serve(stream, answer, &log, &mut login) => {}
                        () = kick.notified() => {}
                    }
                    if let Some(ups) = login {
                        let active = &mut log.lock().unwrap().active;
                        let index = active.iter().position(|a| *a == ups).unwrap();
                        active.remove(index);
                    }
                });
            }
        });
        server
    }

    fn client(&self, user: Option<&str>, password: Option<&str>) -> NutClient {
        NutClient::new(NutConfig {
            host: "127.0.0.1".into(),
            port: self.port,
            username: user.map(Into::into),
            password: password.map(Into::into),
        })
    }

    async fn connected(&self, user: Option<&str>, password: Option<&str>) -> NutClient {
        let mut client = self.client(user, password);
        client.connect().await.unwrap();
        client
    }

    fn attempts(&self) -> usize {
        self.log.lock().unwrap().attempts
    }

    fn connections(&self) -> usize {
        self.log.lock().unwrap().connections
    }

    /// Waits until the server has noticed what the client did.
    async fn expect_active(&self, expected: &[&str]) {
        for _ in 0..100 {
            if self.log.lock().unwrap().active == expected {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("{:?} instead of {expected:?}", self.log.lock().unwrap().active);
    }

    /// Closes every connection, as a restart of the server does.
    async fn kick(&self) {
        self.kick.notify_waiters();
        self.expect_active(&[]).await;
    }
}

async fn serve(stream: TcpStream, answer: Answer, log: &Mutex<Log>, login: &mut Option<String>) {
    let (reader, mut writer) = stream.into_split();
    let mut lines = BufReader::new(reader).lines();
    let (mut user, mut password) = (String::new(), String::new());
    while let Ok(Some(line)) = lines.next_line().await {
        let mut response = String::from("OK\n");
        if let Some(ups) = line.strip_prefix("LIST VAR ") {
            response = format!(
                "BEGIN LIST VAR {ups}\nVAR {ups} ups.status \"OL\"\nEND LIST VAR {ups}\n"
            );
        } else if let Some(ups) = line.strip_prefix("LIST CMD ") {
            response = format!("BEGIN LIST CMD {ups}\nCMD {ups} beeper.mute\nEND LIST CMD {ups}\n");
        } else if let Some(v) = line.strip_prefix("USERNAME ") {
            user = v.trim_matches('"').into();
        } else if let Some(v) = line.strip_prefix("PASSWORD ") {
            password = v.trim_matches('"').into();
        } else if let Some(ups) = line.strip_prefix("LOGIN ") {
            log.lock().unwrap().attempts += 1;
            match answer {
                Answer::Check if login.is_some() => response = "ERR ALREADY-LOGGED-IN\n".into(),
                Answer::Check if user != "admin" || password != "123456" => {
                    response = "ERR ACCESS-DENIED\n".into();
                }
                Answer::Check => {
                    *login = Some(ups.into());
                    log.lock().unwrap().active.push(ups.into());
                }
                Answer::Text(text) => response = text.into(),
                Answer::Never => continue,
                Answer::Late(delay) => tokio::time::sleep(delay).await,
                Answer::Close => return,
            }
        } else if line == "LOGOUT" {
            let _ = writer.write_all(b"OK Goodbye\n").await;
            return;
        }
        if writer.write_all(response.as_bytes()).await.is_err() {
            return;
        }
    }
}

/// What the background polling does each time. The reading has to succeed whatever the login does.
async fn cycle(client: &mut NutClient, ups: &str, wanted: bool) -> LoginState {
    let start = Instant::now();
    assert_eq!(client.poll(ups).await.unwrap().status, "OL");
    let state = client.keep_login(ups, wanted).await;
    assert!(start.elapsed() < Duration::from_secs(10), "{:?}", start.elapsed());
    state
}

#[tokio::test]
async fn it_logs_in_once_and_stays_logged_in() {
    let server = Server::start(Answer::Check).await;
    let mut client = server.connected(Some("admin"), Some("123456")).await;
    for _ in 0..5 {
        assert_eq!(cycle(&mut client, "ups1", true).await, LoginState::LoggedIn);
        server.expect_active(&["ups1"]).await;
    }
    assert_eq!((server.attempts(), server.connections()), (1, 1));

    drop(client);
    server.expect_active(&[]).await;
}

#[tokio::test]
async fn it_logs_in_again_after_a_reconnect() {
    let server = Server::start(Answer::Check).await;
    let mut client = server.connected(Some("admin"), Some("123456")).await;
    assert_eq!(cycle(&mut client, "ups1", true).await, LoginState::LoggedIn);

    server.kick().await;
    // A poll that had to reconnect has used up the time: the login waits for the next one.
    assert_eq!(cycle(&mut client, "ups1", true).await, LoginState::Waiting);
    assert_eq!(server.attempts(), 1);
    assert_eq!(cycle(&mut client, "ups1", true).await, LoginState::LoggedIn);
    server.expect_active(&["ups1"]).await;
    assert_eq!((server.attempts(), server.connections()), (2, 2));
}

#[tokio::test]
async fn it_does_not_log_in_unless_it_is_wanted_and_possible() {
    let server = Server::start(Answer::Check).await;
    let mut client = server.connected(Some("admin"), Some("123456")).await;
    assert_eq!(cycle(&mut client, "ups1", false).await, LoginState::Off);

    for (user, password) in [
        (None, None),
        (Some("admin"), None),
        (Some("admin"), Some("")),
        (Some(""), Some("123456")),
        (Some("  "), Some("123456")),
        (None, Some("123456")),
    ] {
        let mut client = server.connected(user, password).await;
        for _ in 0..2 {
            let state = cycle(&mut client, "ups1", true).await;
            assert_eq!(state, LoginState::NoCredentials, "{user:?} {password:?}");
        }
        assert_eq!(cycle(&mut client, "ups1", false).await, LoginState::Off);
    }
    assert_eq!(server.attempts(), 0);
}

#[tokio::test]
async fn switching_it_off_logs_out_and_the_readings_go_on() {
    let server = Server::start(Answer::Check).await;
    let mut client = server.connected(Some("admin"), Some("123456")).await;
    assert_eq!(cycle(&mut client, "ups1", true).await, LoginState::LoggedIn);

    assert_eq!(cycle(&mut client, "ups1", false).await, LoginState::Off);
    server.expect_active(&[]).await;
    for _ in 0..3 {
        assert_eq!(cycle(&mut client, "ups1", false).await, LoginState::Off);
    }
    assert_eq!(server.attempts(), 1);
    assert_eq!(server.connections(), 2, "one new connection, not one for every reading");
}

#[tokio::test]
async fn another_ups_replaces_the_login() {
    let server = Server::start(Answer::Check).await;
    let mut client = server.connected(Some("admin"), Some("123456")).await;
    assert_eq!(cycle(&mut client, "ups1", true).await, LoginState::LoggedIn);

    let mut state = LoginState::Waiting;
    for _ in 0..3 {
        state = cycle(&mut client, "ups2", true).await;
    }
    assert_eq!(state, LoginState::LoggedIn);
    server.expect_active(&["ups2"]).await;
}

#[tokio::test]
async fn a_rejected_login_is_not_repeated_on_the_same_connection() {
    let server = Server::start(Answer::Check).await;
    let mut client = server.connected(Some("admin"), Some("wrong")).await;
    let rejected = LoginState::Rejected("ACCESS-DENIED".into());
    for _ in 0..5 {
        assert_eq!(cycle(&mut client, "ups1", true).await, rejected);
    }
    assert_eq!((server.attempts(), server.connections()), (1, 1));

    server.kick().await;
    cycle(&mut client, "ups1", true).await;
    assert_eq!(cycle(&mut client, "ups1", true).await, rejected);
    assert_eq!(server.attempts(), 2, "a new connection tries again");
}

#[tokio::test]
async fn a_login_without_an_answer_does_not_disturb_the_readings() {
    let check = |answer| async move {
        let server = Server::start(answer).await;
        let mut client = server.connected(Some("admin"), Some("123456")).await;
        // cycle() checks the readings: a late answer must not be taken for one.
        for _ in 0..5 {
            assert_eq!(cycle(&mut client, "ups1", true).await, LoginState::NoAnswer);
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        assert_eq!(server.attempts(), 1, "not again right after the reconnect");
        assert!(server.connections() <= 2, "{} connections", server.connections());
    };
    tokio::join!(
        check(Answer::Never),
        check(Answer::Late(Duration::from_secs(3))),
        check(Answer::Close),
    );
}

#[tokio::test]
async fn strange_answers_are_no_login() {
    let check = |text: &'static str, expected: LoginState| async move {
        let server = Server::start(Answer::Text(text)).await;
        let mut client = server.connected(Some("admin"), Some("123456")).await;
        for _ in 0..3 {
            assert_eq!(cycle(&mut client, "ups1", true).await, expected, "{text:?}");
        }
        assert_eq!(server.attempts(), 1, "{text:?}");
    };
    let long: &'static str = format!("ERR {}\n", "A".repeat(5000)).leak();
    let huge: &'static str = format!("{}\n", "A".repeat(100_000)).leak();
    // The code is shown on the screen and written to the log.
    let unknown = || LoginState::Rejected("UNKNOWN".into());
    tokio::join!(
        check("ERR\n", unknown()),
        check("ERR \u{1b}[31mred\n", unknown()),
        check("ERR <b>x</b>\n", unknown()),
        check(long, unknown()),
        check("ERR DRIVER-NOT-CONNECTED extra\n", LoginState::Rejected("DRIVER-NOT-CONNECTED".into())),
        check("OK\r\n", LoginState::LoggedIn),
        check("\n", LoginState::NoAnswer),
        check("OKAY\n", LoginState::NoAnswer),
        check("VAR ups1 ups.status \"OB\"\n", LoginState::NoAnswer),
        check("BEGIN LIST VAR ups1\n", LoginState::NoAnswer),
        check(huge, LoginState::NoAnswer),
    );
}

#[tokio::test]
async fn commands_work_after_a_login_without_an_answer() {
    let server = Server::start(Answer::Never).await;
    let mut client = server.connected(Some("admin"), Some("123456")).await;
    assert_eq!(cycle(&mut client, "ups1", true).await, LoginState::NoAnswer);
    assert_eq!(client.list_ups_commands("ups1").await.unwrap(), ["beeper.mute"]);

    let server = Server::start(Answer::Never).await;
    let mut client = server.connected(Some("admin"), Some("123456")).await;
    assert_eq!(cycle(&mut client, "ups1", true).await, LoginState::NoAnswer);
    client.run_instant_cmd("ups1", "beeper.mute").await.unwrap();
}

/// Applying the settings aborts the polling at any point.
#[tokio::test]
async fn the_answer_to_an_aborted_login_is_not_taken_for_another_one() {
    let server = Server::start(Answer::Late(Duration::from_millis(300))).await;
    let mut client = server.connected(Some("admin"), Some("123456")).await;
    client.poll("ups1").await.unwrap();
    let login = client.keep_login("ups1", true);
    assert!(tokio::time::timeout(Duration::from_millis(100), login).await.is_err());
    assert_eq!(client.list_ups_commands("ups1").await.unwrap(), ["beeper.mute"]);
}

/// The longest poll: a slow error, a slow reconnect and a slow reading.
#[tokio::test]
async fn there_is_no_login_after_a_slow_reconnect() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let logins = Arc::new(Mutex::new(0));
    let seen = logins.clone();
    tokio::spawn(async move {
        for first in [true, false] {
            let (stream, _) = listener.accept().await.unwrap();
            let (reader, mut writer) = stream.into_split();
            let mut lines = BufReader::new(reader).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                let (delay, response) = if line.starts_with("LIST VAR") && first {
                    (1800, "ERR DATA-STALE\n")
                } else if line.starts_with("LIST VAR") {
                    (1800, "BEGIN LIST VAR ups1\nVAR ups1 ups.status \"OL\"\nEND LIST VAR ups1\n")
                } else if line.starts_with("LOGIN") {
                    *seen.lock().unwrap() += 1;
                    (60_000, "OK\n")
                } else if line.starts_with("USERNAME") && !first {
                    (4500, "OK\n")
                } else {
                    (0, "OK\n")
                };
                tokio::time::sleep(Duration::from_millis(delay)).await;
                if writer.write_all(response.as_bytes()).await.is_err() {
                    break;
                }
            }
        }
    });
    let mut client = NutClient::new(NutConfig {
        host: "127.0.0.1".into(),
        port,
        username: Some("admin".into()),
        password: Some("123456".into()),
    });
    client.connect().await.unwrap();
    assert_eq!(cycle(&mut client, "ups1", true).await, LoginState::Waiting);
    assert_eq!(*logins.lock().unwrap(), 0);
}

#[test]
fn the_states_have_the_names_the_frontend_expects() {
    let json = |state| serde_json::to_string(&state).unwrap();
    assert_eq!(json(LoginState::Off), r#"{"kind":"off"}"#);
    assert_eq!(json(LoginState::NoCredentials), r#"{"kind":"noCredentials"}"#);
    assert_eq!(json(LoginState::Waiting), r#"{"kind":"waiting"}"#);
    assert_eq!(json(LoginState::LoggedIn), r#"{"kind":"loggedIn"}"#);
    assert_eq!(json(LoginState::NoAnswer), r#"{"kind":"noAnswer"}"#);
    let rejected = LoginState::Rejected("ACCESS-DENIED".into());
    assert_eq!(json(rejected), r#"{"kind":"rejected","detail":"ACCESS-DENIED"}"#);
}
