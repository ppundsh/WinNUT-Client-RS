//! Updater of the app: `--verify-update`, the download and the hand-over to the installer.
//! tests/fixtures/ is one release signed with throw-away keys, copied from the dev-standards
//! updater template. What update_core itself decides is tested there.

use std::collections::HashMap;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use ups_client_lib::update_core::{self, Config, Manifest, Step, MAX_MANIFEST_BYTES};
use ups_client_lib::updater::{self, available_update, fetch, lock_verified, prepare, verify_update_cli, Failure, Https, Limits, Transport, UpdateState};

const LATEST: &str = include_str!("fixtures/latest.json");
const LATEST_CI: &str = include_str!("fixtures/latest-ci.json");
const INSTALLER: &[u8] = include_bytes!("fixtures/installer.bin");
const CONFIG: Config = Config::new(
    "example-owner/demo-repo",
    "demo-app-release",
    include_str!("fixtures/updater.pub"),
    include_str!("fixtures/release-approvers.pub"),
);
const SETUP: &str = "demo-app-1.4.2-windows-x64-setup.exe";
const URL: &str = "https://github.com/example-owner/demo-repo/releases/download/v1.4.2/demo-app-1.4.2-windows-x64-setup.exe";
const CDN: &str = "https://release-assets.githubusercontent.com/file?id=1";

// ---- the app's own configuration ----------------------------------------------------------------

#[test]
fn the_app_can_install_and_reads_its_own_repository() {
    assert!(updater::UPDATES.can_install());
    assert_eq!(
        updater::UPDATES.manifest_url(),
        "https://github.com/ppundsh/WinNUT-Client-RS/releases/latest/download/latest.json"
    );
}

/// v0.1.11 has this key built in; with another one it could not update any more.
#[test]
fn the_update_key_is_the_one_of_released_versions() {
    let public = include_str!("../../assets/updater.pub").trim();
    let digest = update_core::hex(&update_core::sha256(public.as_bytes()));
    assert_eq!(digest, "56bc7ccffe78fbd1980b68ea128241813a702b808c29bdde653159d6ba494522");
}

/// The web view must have no way to install past the approval.
#[test]
fn the_web_view_has_no_updater_plugin() {
    let capabilities = include_str!("../capabilities/default.json");
    assert!(!capabilities.contains("updater:"), "updater permission still granted");
    let manifest = include_str!("../Cargo.toml");
    assert!(!manifest.contains("tauri-plugin-updater"), "plugin still a dependency");
    let package = include_str!("../../package.json");
    assert!(!package.contains("plugin-updater"), "npm plugin still a dependency");
}

/// As tauri-plugin-updater 2.9.0 did in its default (passive) mode, without the /ARGS that repeats
/// the arguments of the app: it reads none.
#[test]
fn installer_arguments_are_those_of_earlier_versions() {
    assert_eq!(updater::INSTALLER_ARGS, ["/P", "/R", "/UPDATE"]);
}

// ---- --verify-update ----------------------------------------------------------------------------

fn release(json: &str, installer: &[u8]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("latest.json"), json).unwrap();
    fs::write(dir.path().join(SETUP), installer).unwrap();
    dir
}

/// Runs `app.exe --verify-update <file>`.
fn cli(file: &Path) -> Option<i32> {
    let args = [OsString::from("app.exe"), "--verify-update".into(), file.into()];
    verify_update_cli(&CONFIG, args)
}

#[test]
fn verify_update_accepts_the_release_of_ci() {
    let dir = release(LATEST_CI, INSTALLER);
    assert_eq!(cli(&dir.path().join("latest.json")), Some(0));
}

#[test]
fn verify_update_refuses_anything_else() {
    let mut changed = INSTALLER.to_vec();
    changed[0] ^= 1;
    let sha = LATEST_CI.replace("4934ea06", "00000000");
    let up = LATEST_CI.replace(SETUP, "../latest.json");
    let ads = LATEST_CI.replace(SETUP, "setup.exe:stream");
    for (what, json, data) in [
        ("changed installer", LATEST_CI, &changed[..]),
        ("empty installer", LATEST_CI, &[][..]),
        ("wrong hash", &sha, INSTALLER),
        ("path in the file name", &up, INSTALLER),
        ("alternate data stream", &ads, INSTALLER),
        ("not JSON", "{", INSTALLER),
        ("empty", "", INSTALLER),
        ("no platforms", "{}", INSTALLER),
        ("with an approval", LATEST, INSTALLER),
    ] {
        let dir = release(json, data);
        assert_eq!(cli(&dir.path().join("latest.json")), Some(1), "{what}");
    }
}

#[test]
fn verify_update_needs_both_files() {
    let dir = release(LATEST_CI, INSTALLER);
    assert_eq!(cli(&dir.path().join("missing.json")), Some(1));
    assert_eq!(cli(dir.path()), Some(1), "a folder");
    fs::remove_file(dir.path().join(SETUP)).unwrap();
    assert_eq!(cli(&dir.path().join("latest.json")), Some(1));
}

#[test]
fn verify_update_stops_at_an_oversized_document() {
    // Still valid JSON when padded, so only the size can make the difference.
    let pad = |size: usize| format!("{LATEST_CI}{}", " ".repeat(size - LATEST_CI.len()));
    let at_the_limit = release(&pad(MAX_MANIFEST_BYTES), INSTALLER);
    assert_eq!(cli(&at_the_limit.path().join("latest.json")), Some(0));
    let over = release(&pad(MAX_MANIFEST_BYTES + 1), INSTALLER);
    assert_eq!(cli(&over.path().join("latest.json")), Some(1));
}

#[test]
fn only_the_exact_command_line_is_the_self_check() {
    let run = |args: &[&str]| verify_update_cli(&CONFIG, args.iter().map(OsString::from));
    assert_eq!(run(&["app.exe"]), None);
    assert_eq!(run(&["app.exe", "--minimized"]), None);
    assert_eq!(run(&[]), None);
    assert_eq!(run(&["app.exe", "--verify-update"]), Some(2));
    assert_eq!(run(&["app.exe", "--verify-update", "a", "b"]), Some(2));
}

// ---- download -----------------------------------------------------------------------------------

#[derive(Clone)]
enum Reply {
    /// status, extra header lines, body
    Send(u16, String, Vec<u8>),
    /// Announces more than it sends, then stays silent.
    Stall,
}

fn ok(body: &[u8]) -> Reply {
    Reply::Send(200, format!("content-length: {}\r\n", body.len()), body.to_vec())
}

fn redirect(to: &str) -> Reply {
    Reply::Send(302, format!("location: {to}\r\ncontent-length: 0\r\n"), Vec::new())
}

/// Sends every request to a local server, with the real address in a header.
struct Mock {
    client: reqwest::Client,
    base: String,
    seen: Arc<std::sync::Mutex<Vec<String>>>,
}

impl Transport for Mock {
    async fn get(&self, url: &str) -> Result<reqwest::Response, String> {
        self.seen.lock().unwrap().push(url.to_string());
        self.client.get(&self.base).header("x-url", url).send().await.map_err(|e| e.to_string())
    }
}

async fn mock(replies: &[(&str, Reply)]) -> Mock {
    let replies: Arc<HashMap<String, Reply>> = Arc::new(replies.iter().map(|(u, r)| (u.to_string(), r.clone())).collect());
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}/", listener.local_addr().unwrap());
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let replies = replies.clone();
            tokio::spawn(async move {
                let mut request = Vec::new();
                while !request.ends_with(b"\r\n\r\n") {
                    let Ok(byte) = socket.read_u8().await else { return };
                    request.push(byte);
                }
                let request = String::from_utf8(request).unwrap();
                let url = request.lines().find_map(|l| l.strip_prefix("x-url: ")).unwrap_or("");
                match replies.get(url).cloned().unwrap_or(Reply::Send(404, "content-length: 0\r\n".into(), vec![])) {
                    Reply::Send(status, headers, body) => {
                        let head = format!("HTTP/1.1 {status} X\r\n{headers}connection: close\r\n\r\n");
                        let _ = socket.write_all(head.as_bytes()).await;
                        let _ = socket.write_all(&body).await;
                    }
                    Reply::Stall => {
                        let _ = socket.write_all(b"HTTP/1.1 200 X\r\ncontent-length: 100\r\n\r\nabc").await;
                        tokio::time::sleep(Duration::from_secs(60)).await;
                    }
                }
            });
        }
    });
    let client = reqwest::Client::builder().redirect(reqwest::redirect::Policy::none()).no_proxy().build().unwrap();
    Mock { client, base, seen: Arc::default() }
}

fn limits() -> Limits {
    Limits { total: Duration::from_secs(5), redirects: 5 }
}

async fn get(m: &Mock, url: &str, max: usize) -> Result<Vec<u8>, String> {
    fetch(&CONFIG, m, url, max, limits(), |_, _| {}).await
}

#[tokio::test]
async fn follows_the_redirect_of_github_and_reports_progress() {
    let m = mock(&[(URL, redirect(CDN)), (CDN, ok(INSTALLER))]).await;
    let mut last = (0, None);
    let body = fetch(&CONFIG, &m, URL, 1000, limits(), |n, total| last = (n, total)).await.unwrap();
    assert_eq!(body, INSTALLER);
    let size = INSTALLER.len() as u64;
    assert_eq!(last, (size, Some(size)));
}

/// None of these addresses may be requested, neither first nor after a redirect.
#[tokio::test]
async fn requests_only_allowed_addresses() {
    for bad in [
        "http://github.com/example-owner/demo-repo/releases/download/v1.4.2/x.exe",
        "https://example.com/x.exe",
        "https://github.com/other/repo/releases/download/v1.4.2/x.exe",
        "https://github.com.example.com/x",
        "https://user@github.com/example-owner/demo-repo/releases/x",
        "//example.com/x",
        "/example-owner/demo-repo/releases/x",
        "",
    ] {
        let m = mock(&[(URL, redirect(bad))]).await;
        assert!(get(&m, bad, 1000).await.is_err(), "first: {bad}");
        assert!(m.seen.lock().unwrap().is_empty(), "requested: {bad}");
        assert!(get(&m, URL, 1000).await.is_err(), "redirect: {bad}");
        assert_eq!(*m.seen.lock().unwrap(), [URL], "followed: {bad}");
    }
}

#[tokio::test]
async fn stops_after_the_allowed_number_of_redirects() {
    let m = mock(&[(URL, redirect(URL))]).await;
    assert!(get(&m, URL, 1000).await.is_err());
    assert_eq!(m.seen.lock().unwrap().len(), 6, "the first request and five redirects");
}

#[tokio::test]
async fn refuses_errors_and_wrong_sizes() {
    let no_length = Reply::Send(200, String::new(), vec![7; 2000]);
    let m = mock(&[
        (URL, ok(&[7; 2000])),
        (CDN, no_length),
        ("https://objects.githubusercontent.com/short", Reply::Send(200, "content-length: 50\r\n".into(), vec![7; 10])),
        ("https://objects.githubusercontent.com/empty", ok(&[])),
        ("https://objects.githubusercontent.com/500", Reply::Send(500, "content-length: 3\r\n".into(), b"abc".to_vec())),
        ("https://objects.githubusercontent.com/206", Reply::Send(206, "content-length: 3\r\n".into(), b"abc".to_vec())),
        ("https://objects.githubusercontent.com/nowhere", Reply::Send(302, "content-length: 0\r\n".into(), vec![])),
    ])
    .await;
    assert!(get(&m, URL, 1999).await.is_err(), "announced size over the limit");
    assert!(get(&m, CDN, 1999).await.is_err(), "size over the limit, not announced");
    assert_eq!(get(&m, CDN, 2000).await.unwrap().len(), 2000, "exactly the limit");
    for path in ["short", "empty", "500", "206", "nowhere", "404"] {
        assert!(get(&m, &format!("https://objects.githubusercontent.com/{path}"), 1000).await.is_err(), "{path}");
    }
}

#[tokio::test]
async fn gives_up_at_the_time_limit() {
    let m = mock(&[(URL, Reply::Stall)]).await;
    let start = Instant::now();
    let short = Limits { total: Duration::from_millis(500), redirects: 5 };
    assert!(fetch(&CONFIG, &m, URL, 1000, short, |_, _| {}).await.is_err());
    assert!(start.elapsed() < Duration::from_secs(5));
}

/// The real transport refuses plain HTTP by itself.
#[tokio::test]
async fn the_real_transport_uses_https_only() {
    let m = mock(&[]).await;
    assert!(Https::new().unwrap().get(&m.base).await.is_err());
}

// ---- hand-over to the installer -----------------------------------------------------------------

fn manifest() -> Manifest {
    CONFIG.parse_manifest(LATEST.as_bytes()).unwrap()
}

fn entries(dir: &Path) -> Vec<PathBuf> {
    fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()).collect()
}

#[test]
fn prepares_a_verified_installer_that_cannot_be_replaced() {
    let parent = tempfile::tempdir().unwrap();
    let ready = prepare(&CONFIG, &manifest(), INSTALLER, "1.4.1", parent.path()).unwrap();
    let file = ready.path().to_path_buf();
    assert_eq!(fs::read(&file).unwrap(), INSTALLER);
    assert_eq!(file.extension().unwrap(), "exe");
    assert_ne!(file.parent().unwrap(), parent.path(), "in a folder of its own");

    assert!(fs::write(&file, b"other").is_err(), "written while in use");
    assert!(fs::OpenOptions::new().append(true).open(&file).is_err(), "opened for writing");
    assert!(fs::remove_file(&file).is_err(), "deleted while in use");
    assert!(fs::rename(&file, parent.path().join("x.exe")).is_err(), "moved while in use");
    assert_eq!(fs::read(&file).unwrap(), INSTALLER);

    drop(ready);
    assert!(entries(parent.path()).is_empty(), "removed when it is not started");
}

#[test]
fn a_failed_step_is_named_and_leaves_no_file() {
    let good = manifest();
    let mut changed = INSTALLER.to_vec();
    changed[0] ^= 1;
    let sha = Manifest { sha256: "0".repeat(64), ..good.clone() };
    let version = Manifest { version: "1.4.3".into(), ..good.clone() };
    let none = Manifest { approval: String::new(), ..good.clone() };
    let junk = Manifest { approval: "-----BEGIN PGP SIGNATURE-----\n\nAAAA\n-----END PGP SIGNATURE-----".into(), ..good.clone() };
    for (what, manifest, data, installed, step) in [
        ("changed installer", &good, &changed[..], "1.4.1", Step::Minisign),
        ("wrong hash", &sha, INSTALLER, "1.4.1", Step::Sha256),
        ("no approval", &none, INSTALLER, "1.4.1", Step::Approval),
        ("invalid approval", &junk, INSTALLER, "1.4.1", Step::Approval),
        ("approval of another version", &version, INSTALLER, "1.4.1", Step::Approval),
        ("same version", &good, INSTALLER, "1.4.2", Step::Version),
        ("older version", &good, INSTALLER, "2.0.0", Step::Version),
    ] {
        let parent = tempfile::tempdir().unwrap();
        let error = prepare(&CONFIG, manifest, data, installed, parent.path()).err().unwrap_or_else(|| panic!("{what}: accepted"));
        assert_eq!(error.step, Some(step), "{what}");
        assert!(entries(parent.path()).is_empty(), "{what}: file left behind");
    }
}

#[test]
fn an_approval_of_another_key_is_refused() {
    const OTHER: Config = Config::new(
        "example-owner/demo-repo",
        "demo-app-release",
        include_str!("fixtures/updater.pub"),
        include_str!("../../assets/release-approvers.pub"),
    );
    let parent = tempfile::tempdir().unwrap();
    let error = prepare(&OTHER, &manifest(), INSTALLER, "1.4.1", parent.path()).err().expect("accepted");
    assert_eq!(error.step, Some(Step::Approval));
}

/// The installer still runs when the app ends, so its folder stays; the next update removes it.
#[test]
fn removes_what_an_earlier_update_left_and_nothing_else() {
    let parent = tempfile::tempdir().unwrap();
    let old = parent.path().join(format!("{}old", updater::FOLDER_PREFIX));
    fs::create_dir(&old).unwrap();
    fs::write(old.join("setup.exe"), b"x").unwrap();
    let other = parent.path().join("other");
    fs::create_dir(&other).unwrap();
    drop(prepare(&CONFIG, &manifest(), INSTALLER, "1.4.1", parent.path()).unwrap());
    assert_eq!(entries(parent.path()), [other]);
}

#[test]
fn an_unusable_folder_is_an_error() {
    let parent = tempfile::tempdir().unwrap();
    let error = prepare(&CONFIG, &manifest(), INSTALLER, "1.4.1", &parent.path().join("missing")).err().expect("accepted");
    assert_eq!(error.step, None);
}

// ---- what the web view is told ------------------------------------------------------------------

#[test]
fn finds_a_newer_release_only() {
    let version = |installed| available_update(&CONFIG, LATEST.as_bytes(), installed).unwrap().map(|m| m.version);
    assert_eq!(version("1.4.1").as_deref(), Some("1.4.2"));
    assert_eq!(version("1.4.2"), None);
}

/// A published document without a usable approval names that step, not only a parser message.
#[test]
fn a_document_that_lacks_a_proof_names_the_step() {
    let edit = |field: &str, value: Option<serde_json::Value>| {
        let mut json: serde_json::Value = serde_json::from_str(LATEST).unwrap();
        let platform = json["platforms"]["windows-x86_64"].as_object_mut().unwrap();
        match value {
            Some(v) => platform.insert(field.into(), v),
            None => platform.remove(field),
        };
        json.to_string()
    };
    for (field, step) in [("approval", Step::Approval), ("signature", Step::Minisign), ("sha256", Step::Sha256)] {
        for value in [None, Some("".into()), Some(7.into())] {
            let error = available_update(&CONFIG, edit(field, value.clone()).as_bytes(), "1.4.1").unwrap_err();
            assert_eq!(error.step, Some(step), "{field}: {value:?}");
        }
    }
    let error = available_update(&CONFIG, b"{", "1.4.1").unwrap_err();
    assert_eq!(error.step, None);
}

/// useUpdater.ts chooses the message by these names.
#[test]
fn failures_reach_the_web_view_with_the_step_name() {
    for (step, name) in [
        (Some(Step::Minisign), Some("minisign")),
        (Some(Step::Sha256), Some("sha256")),
        (Some(Step::Approval), Some("approval")),
        (Some(Step::Version), Some("version")),
        (None, None),
    ] {
        let sent = serde_json::to_value(Failure { step, reason: "why".into() }).unwrap();
        assert_eq!(sent, serde_json::json!({ "step": name, "message": "why" }));
    }
}

/// The file may change between writing it and locking it: what counts is what the lock holds.
#[test]
fn a_file_replaced_before_the_lock_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join(SETUP);
    fs::write(&file, INSTALLER).unwrap();
    assert!(lock_verified(&CONFIG, &manifest(), &file, "1.4.1").is_ok());
    fs::write(&file, b"MZ another program").unwrap();
    assert_eq!(lock_verified(&CONFIG, &manifest(), &file, "1.4.1").unwrap_err().step, Some(Step::Minisign));
}

// ---- waiting for the confirmation ---------------------------------------------------------------

fn ready(parent: &Path) -> updater::Prepared {
    prepare(&CONFIG, &manifest(), INSTALLER, "1.4.1", parent).unwrap()
}

#[test]
fn nothing_can_be_installed_before_a_verified_download() {
    let error = UpdateState::default().take().err().expect("something to install");
    assert_eq!(error.step, None);
}

#[test]
fn a_verified_download_waits_protected_and_is_handed_out_once() {
    let parent = tempfile::tempdir().unwrap();
    let state = UpdateState::default();
    state.hold(ready(parent.path()));
    let folder = entries(parent.path()).remove(0);
    let file = entries(&folder).remove(0);
    assert!(fs::write(&file, b"other").is_err(), "written while waiting");
    assert_eq!(state.take().unwrap().path(), file);
    assert!(state.take().is_err(), "handed out twice");
}

#[test]
fn cancelling_deletes_the_download() {
    let parent = tempfile::tempdir().unwrap();
    let state = UpdateState::default();
    state.discard();
    state.hold(ready(parent.path()));
    state.discard();
    assert!(entries(parent.path()).is_empty(), "file left behind");
    assert!(state.take().is_err());
}

#[test]
fn a_second_update_step_is_refused_until_the_first_one_ends() {
    let state = UpdateState::default();
    let first = state.only_one().unwrap();
    let error = state.only_one().expect_err("a second step");
    assert_eq!(error.step, None);
    drop(first);
    assert!(state.only_one().is_ok());
}

// ---- starting it --------------------------------------------------------------------------------

/// Signs with software keys, as in the tests of the shared updater, so that a real program passes.
mod signed {
    use super::*;
    use ed25519_compact::{KeyPair, Seed};
    use ups_client_lib::update_core::{hex, sha256, sha512};

    const KEY_ID: [u8; 8] = [1, 2, 3, 4, 5, 6, 7, 8];

    fn b64(b: &[u8]) -> String {
        const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut out = String::new();
        for c in b.chunks(3) {
            let n = (c[0] as usize) << 16 | (*c.get(1).unwrap_or(&0) as usize) << 8 | *c.get(2).unwrap_or(&0) as usize;
            for k in 0..4 {
                out.push(if k <= c.len() { A[n >> (18 - 6 * k) & 63] as char } else { '=' });
            }
        }
        out
    }

    fn pair(n: u8) -> KeyPair {
        KeyPair::from_seed(Seed::new([n; 32]))
    }

    fn sign(k: &KeyPair, message: &[u8]) -> [u8; 64] {
        *k.sk.sign(message, None)
    }

    fn approval(k: &KeyPair, message: &str) -> String {
        let mut body = vec![4, 0, 22, 10, 0, 6, 5, 2, 1, 2, 3, 4];
        let hashed = body.len() as u32;
        let digest = sha512(&[message.as_bytes(), &body, &[4, 0xff], &hashed.to_be_bytes()].concat());
        body.extend([0, 0, digest[0], digest[1]]);
        for half in sign(k, &digest).chunks(32) {
            let v: Vec<u8> = half.iter().copied().skip_while(|b| *b == 0).collect();
            let bits = v.len() * 8 - v[0].leading_zeros() as usize;
            body.extend((bits as u16).to_be_bytes());
            body.extend(v);
        }
        let packet = [&[0x88, body.len() as u8], &body[..]].concat();
        format!("-----BEGIN PGP SIGNATURE-----\n\n{}\n=AAAA\n-----END PGP SIGNATURE-----", b64(&packet))
    }

    pub fn release(data: &[u8]) -> (Config, Manifest) {
        let (ci, approver) = (pair(1), pair(2));
        let signature = sign(&ci, data);
        let sha = hex(&sha256(data));
        let config = Config::new(
            "example-owner/demo-repo",
            "demo-app-release",
            &format!("untrusted comment: x\n{}\n", b64(&[b"Ed", &KEY_ID[..], &ci.pk[..]].concat())),
            &format!("openpgp ssh-ed25519 {}", b64(&[&[0, 0, 0, 11], &b"ssh-ed25519"[..], &[0, 0, 0, 32], &approver.pk[..]].concat())),
        );
        let manifest = Manifest {
            version: "1.4.2".into(),
            signature: format!(
                "untrusted comment: x\n{}\ntrusted comment: x\n{}\n",
                b64(&[b"Ed", &KEY_ID[..], &signature[..]].concat()),
                b64(&sign(&ci, &[&signature[..], b"x"].concat()))
            ),
            approval: approval(&approver, &format!("demo-app-release\nversion=1.4.2\nsha256={sha}\n")),
            sha256: sha,
            ..manifest()
        };
        (config, manifest)
    }
}

/// The protected file must still start (error 32 otherwise). whoami rejects the arguments and ends.
#[cfg(windows)]
#[test]
fn starts_the_protected_installer_and_keeps_its_folder() {
    let program = fs::read(r"C:\Windows\System32\whoami.exe").unwrap();
    let (config, manifest) = signed::release(&program);
    let parent = tempfile::tempdir().unwrap();
    let ready = prepare(&config, &manifest, &program, "1.4.1", parent.path()).unwrap();
    ready.launch().unwrap();
    assert_eq!(entries(parent.path()).len(), 1, "the installer still needs its folder");
}

#[test]
fn an_installer_that_does_not_start_is_removed() {
    let (config, manifest) = signed::release(b"not a program");
    let parent = tempfile::tempdir().unwrap();
    let ready = prepare(&config, &manifest, b"not a program", "1.4.1", parent.path()).unwrap();
    assert_eq!(ready.launch().expect_err("started").step, None);
    assert!(entries(parent.path()).is_empty());
}
