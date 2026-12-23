//! Limits on what the server may send. The server here stops without closing the connection once it
//! is over a limit, so a client that first reads the whole line or list waits for its time limit.
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;
use ups_client_lib::nut::{client::NutClient, models::NutConfig};

const LINE_LIMIT: usize = 8192; // the line end included
const RESPONSE_LIMIT: usize = 1024 * 1024;

/// Answers `LIST CMD` with `first` on the first connection and with one command on later ones.
async fn client_of(first: Vec<u8>) -> NutClient {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        let mut answer = first;
        loop {
            let (stream, _) = listener.accept().await.unwrap();
            let answer = std::mem::replace(&mut answer, list(&["beeper.mute".into()]));
            tokio::spawn(async move {
                let (reader, mut writer) = stream.into_split();
                let mut lines = BufReader::new(reader).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    if line.starts_with("LIST CMD") && writer.write_all(&answer).await.is_err() {
                        return;
                    }
                }
            });
        }
    });
    let config = NutConfig { host: "127.0.0.1".into(), port, username: None, password: None };
    let mut client = NutClient::new(config);
    client.connect().await.unwrap();
    client
}

fn list(names: &[String]) -> Vec<u8> {
    let mut text = String::from("BEGIN LIST CMD ups\n");
    for name in names {
        text += &format!("CMD ups {name}\n");
    }
    (text + "END LIST CMD ups\n").into_bytes()
}

/// A name that makes its line `bytes` long, the line end included.
fn name_for(bytes: usize) -> String {
    "a".repeat(bytes - "CMD ups \n".len())
}

/// The answer is refused at once, and the next command gets its own answer.
async fn is_refused(answer: Vec<u8>, what: &str) {
    let mut client = client_of(answer).await;
    let start = Instant::now();
    assert!(client.list_ups_commands("ups").await.is_err(), "{what}");
    assert!(start.elapsed() < Duration::from_secs(3), "{what}: {:?}", start.elapsed());
    assert_eq!(client.list_ups_commands("ups").await.unwrap(), ["beeper.mute"], "{what}");
}

#[tokio::test]
async fn a_line_without_an_end_is_refused_at_the_limit() {
    let begin = || b"BEGIN LIST CMD ups\n".to_vec();
    tokio::join!(
        is_refused(vec![b'A'; LINE_LIMIT + 1], "first line"),
        is_refused([begin(), vec![b'A'; LINE_LIMIT + 1]].concat(), "line of a list"),
        is_refused([begin(), vec![b'A'; 3_000_000]].concat(), "much more than the limit"),
        // One byte, then characters of three bytes: the limit lies within a character.
        is_refused([b"A".to_vec(), "電".repeat(3000).into_bytes()].concat(), "split character"),
        is_refused(vec![0xff; LINE_LIMIT + 1], "too long and not UTF-8"),
    );
}

#[tokio::test]
async fn a_short_line_that_is_not_text_is_refused() {
    tokio::join!(
        is_refused(b"\xff\xfe\n".to_vec(), "first line"),
        is_refused(b"BEGIN LIST CMD ups\nCMD ups \xff\n".to_vec(), "line of a list"),
    );
}

#[tokio::test]
async fn a_line_may_be_as_long_as_the_limit() {
    let longest = name_for(LINE_LIMIT);
    let mut client = client_of(list(std::slice::from_ref(&longest))).await;
    assert_eq!(client.list_ups_commands("ups").await.unwrap(), [longest]);

    is_refused(list(&[name_for(LINE_LIMIT + 1)]), "one byte more").await;
}

#[tokio::test]
async fn a_long_list_is_refused_at_the_limit_of_the_response() {
    // Fewer lines than the limit of lines, and no end.
    let mut answer = list(&vec![name_for(400); RESPONSE_LIMIT / 400 + 10]);
    answer.truncate(answer.len() - "END LIST CMD ups\n".len());
    assert!(answer.len() > RESPONSE_LIMIT && answer.len() < RESPONSE_LIMIT + 10_000);
    is_refused(answer, "long list").await;
}

#[tokio::test]
async fn a_list_below_the_limit_of_the_response_is_read() {
    let names = vec![name_for(400); RESPONSE_LIMIT / 400 - 10];
    let mut client = client_of(list(&names)).await;
    assert_eq!(client.list_ups_commands("ups").await.unwrap().len(), names.len());
}
