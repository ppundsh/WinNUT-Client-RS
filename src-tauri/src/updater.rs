//! Updater of the app: `--verify-update`, the download and the hand-over to the installer.
//! What decides whether an update is accepted is in `update_core`.

use std::ffi::{OsStr, OsString};
use std::fs::{self, File};
use std::future::Future;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{MutexGuard, PoisonError};
use std::time::Duration;

use serde::ser::{Serialize, SerializeStruct, Serializer};
use tauri::{AppHandle, Emitter, State};

use crate::update_core::{
    Config, Download, Manifest, Step, MAX_INSTALLER_BYTES, MAX_MANIFEST_BYTES, PLATFORM_KEY,
};

pub const UPDATES: Config = Config::new(
    "ppundsh/WinNUT-Client-RS",
    "winnut-client-rs-release",
    include_str!("../../assets/updater.pub"),
    include_str!("../../assets/release-approvers.pub"),
);

/// Prefix of the temporary folder that holds a downloaded installer.
pub const FOLDER_PREFIX: &str = "winnut-client-rs-update-";
/// What tauri-plugin-updater passed to the NSIS installer in its passive mode. The /ARGS it added
/// to repeat the arguments of the app is left out: the app reads none.
pub const INSTALLER_ARGS: [&str; 3] = ["/P", "/R", "/UPDATE"];

const MAX_REDIRECTS: usize = 5;
const CHECK_TIME: Duration = Duration::from_secs(60);
const DOWNLOAD_TIME: Duration = Duration::from_secs(15 * 60);

// ---- --verify-update ----------------------------------------------------------------------------

/// Handles `<app> --verify-update <latest.json>`; `args` includes the program name. Returns the
/// exit code, or None when this is not the self-check.
pub fn verify_update_cli(cfg: &Config, args: impl IntoIterator<Item = OsString>) -> Option<i32> {
    let args: Vec<OsString> = args.into_iter().collect();
    if args.get(1).map(OsString::as_os_str) != Some(OsStr::new("--verify-update")) {
        return None;
    }
    let [_, _, file] = args.as_slice() else {
        eprintln!("usage: --verify-update <latest.json>");
        return Some(2);
    };
    match verify_release(cfg, Path::new(file)) {
        Ok(()) => Some(0),
        Err(reason) => {
            eprintln!("verify-update: {reason}");
            Some(1)
        }
    }
}

/// Checks the `latest.json` against the installer that lies beside it.
fn verify_release(cfg: &Config, file: &Path) -> Result<(), String> {
    let body = read_limited(file, MAX_MANIFEST_BYTES)?;
    if body.len() > MAX_MANIFEST_BYTES {
        return Err("latest.json: too large".into());
    }
    let json: serde_json::Value =
        serde_json::from_slice(&body).map_err(|e| format!("latest.json: {e}"))?;
    let url = json["platforms"][PLATFORM_KEY]["url"]
        .as_str()
        .ok_or("latest.json: no installer address")?;
    let installer = file.with_file_name(installer_name(url)?);
    let data = read_limited(&installer, MAX_INSTALLER_BYTES)?;
    cfg.self_check(&body, &data)?;
    Ok(())
}

/// Reads at most `max + 1` bytes, so that the caller can tell an oversized file.
fn read_limited(path: &Path, max: usize) -> Result<Vec<u8>, String> {
    let fail = |e: io::Error| format!("{}: {e}", path.display());
    // A device name must not be opened: reading it may never end.
    if !fs::metadata(path).map_err(fail)?.is_file() {
        return Err(format!("{}: not a file", path.display()));
    }
    let mut data = Vec::new();
    File::open(path)
        .map_err(fail)?
        .take(max as u64 + 1)
        .read_to_end(&mut data)
        .map_err(fail)?;
    Ok(data)
}

/// The file name of the installer: the last part of its address.
fn installer_name(url: &str) -> Result<&str, String> {
    let name = url.rsplit('/').next().unwrap_or("");
    let plain = |c: u8| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'-');
    if name.starts_with(|c: char| c.is_ascii_alphanumeric()) && name.bytes().all(plain) {
        Ok(name)
    } else {
        Err("installer address: unusable file name".into())
    }
}

// ---- download -----------------------------------------------------------------------------------

/// One GET request without following redirects.
pub trait Transport {
    fn get(&self, url: &str) -> impl Future<Output = Result<reqwest::Response, String>> + Send;
}

pub struct Https(reqwest::Client);

impl Https {
    pub fn new() -> Result<Https, String> {
        reqwest::Client::builder()
            .https_only(true)
            .min_tls_version(reqwest::tls::Version::TLS_1_2)
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(15))
            .read_timeout(Duration::from_secs(30))
            .user_agent("WinNUT-Client-RS")
            .build()
            .map(Https)
            .map_err(|e| e.to_string())
    }
}

impl Transport for Https {
    async fn get(&self, url: &str) -> Result<reqwest::Response, String> {
        self.0.get(url).send().await.map_err(|e| e.to_string())
    }
}

pub struct Limits {
    /// For all requests and the whole body together.
    pub total: Duration,
    pub redirects: usize,
}

/// Downloads at most `max` bytes; every address is checked before it is requested.
/// `progress` receives the bytes so far and the announced size.
pub async fn fetch(
    cfg: &Config,
    transport: &impl Transport,
    url: &str,
    max: usize,
    limits: Limits,
    mut progress: impl FnMut(u64, Option<u64>),
) -> Result<Vec<u8>, String> {
    let request = async move {
        let mut url = url.to_string();
        for _ in 0..=limits.redirects {
            cfg.check_address(&url)?;
            let mut response = transport.get(&url).await?;
            match response.status().as_u16() {
                200 => {
                    let total = response.content_length();
                    let mut download = Download::new(max, total)?;
                    let mut received = 0;
                    while let Some(chunk) = response.chunk().await.map_err(|e| e.to_string())? {
                        download.push(&chunk)?;
                        received += chunk.len() as u64;
                        progress(received, total);
                    }
                    return download.finish();
                }
                301 | 302 | 303 | 307 | 308 => {
                    url = response
                        .headers()
                        .get(reqwest::header::LOCATION)
                        .and_then(|v| v.to_str().ok())
                        .ok_or("download: redirect without a usable address")?
                        .to_string();
                }
                status => return Err(format!("download: HTTP status {status}")),
            }
        }
        Err("download: too many redirects".to_string())
    };
    tokio::time::timeout(limits.total, request)
        .await
        .map_err(|_| "download: time limit reached".to_string())?
}

// ---- check --------------------------------------------------------------------------------------

/// As [`Config::available_update`] without pre-releases; a document that lacks a usable proof
/// names that step.
pub fn available_update(
    cfg: &Config,
    body: &[u8],
    installed: &str,
) -> Result<Option<Manifest>, Failure> {
    cfg.available_update(body, installed, false)
        .map_err(|reason| {
            // update_core starts the message with the name of the field.
            let step = [
                ("approval: ", Step::Approval),
                ("signature: ", Step::Minisign),
                ("sha256: ", Step::Sha256),
            ]
            .into_iter()
            .find_map(|(prefix, step)| reason.starts_with(prefix).then_some(step));
            Failure { step, reason }
        })
}

// ---- hand-over to the installer -----------------------------------------------------------------

/// Why an update was not installed; `step` is None for network and file errors.
#[derive(Debug)]
pub struct Failure {
    pub step: Option<Step>,
    pub reason: String,
}

impl Failure {
    fn other(reason: impl ToString) -> Failure {
        Failure {
            step: None,
            reason: reason.to_string(),
        }
    }
}

impl Serialize for Failure {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let step = self.step.map(|step| match step {
            Step::Minisign => "minisign",
            Step::Sha256 => "sha256",
            Step::Approval => "approval",
            Step::Version => "version",
        });
        let mut out = serializer.serialize_struct("Failure", 2)?;
        out.serialize_field("step", &step)?;
        out.serialize_field("message", &self.reason)?;
        out.end()
    }
}

/// A verified installer on disk that nobody else can change.
pub struct Prepared {
    // Fields drop in this order: the handle must be closed before the folder is removed.
    handle: File,
    path: PathBuf,
    folder: tempfile::TempDir,
}

impl Prepared {
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Starts the installer. Its folder stays then, for the next update to remove.
    pub fn launch(self) -> Result<(), Failure> {
        let Prepared {
            handle,
            path,
            folder,
        } = self;
        let started = Command::new(&path).args(INSTALLER_ARGS).spawn();
        drop(handle);
        match started {
            Ok(_) => {
                let _ = folder.keep();
                Ok(())
            }
            Err(e) => Err(Failure::other(format!("cannot start the installer: {e}"))),
        }
    }
}

/// Verifies the download, writes it into a new folder in `parent` and verifies it again through
/// the handle that protects it.
pub fn prepare(
    cfg: &Config,
    manifest: &Manifest,
    data: &[u8],
    installed: &str,
    parent: &Path,
) -> Result<Prepared, Failure> {
    verify(cfg, manifest, data, installed)?;
    let name = installer_name(&manifest.url).map_err(Failure::other)?;

    remove_leftovers(parent);
    let folder = tempfile::Builder::new()
        .prefix(FOLDER_PREFIX)
        .tempdir_in(parent)
        .map_err(Failure::other)?;
    let path = folder.path().join(name);
    write_new(&path, data).map_err(Failure::other)?;

    let handle = lock_verified(cfg, manifest, &path, installed)?;

    Ok(Prepared {
        handle,
        path,
        folder,
    })
}

/// Locks the file against changes, then verifies what it holds through the returned handle.
pub fn lock_verified(
    cfg: &Config,
    manifest: &Manifest,
    path: &Path,
    installed: &str,
) -> Result<File, Failure> {
    let handle = open_locked(path).map_err(Failure::other)?;
    let mut held = Vec::new();
    (&handle)
        .take(MAX_INSTALLER_BYTES as u64 + 1)
        .read_to_end(&mut held)
        .map_err(Failure::other)?;
    verify(cfg, manifest, &held, installed)?;
    Ok(handle)
}

fn verify(cfg: &Config, manifest: &Manifest, data: &[u8], installed: &str) -> Result<(), Failure> {
    cfg.verify_download(manifest, data, installed, false)
        .map(drop)
        .map_err(|e| Failure {
            step: Some(e.step),
            reason: e.reason,
        })
}

/// Removes folders of earlier updates; links are not followed, and what is in use stays.
fn remove_leftovers(parent: &Path) {
    let Ok(entries) = fs::read_dir(parent) else {
        return;
    };
    for entry in entries.flatten() {
        let ours = entry
            .file_name()
            .to_string_lossy()
            .starts_with(FOLDER_PREFIX);
        if ours && entry.file_type().is_ok_and(|t| t.is_dir()) {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
}

/// Writes the file and closes the writing handle.
fn write_new(path: &Path, data: &[u8]) -> io::Result<()> {
    let mut file = File::options().write(true).create_new(true).open(path)?;
    file.write_all(data)?;
    file.sync_all()
}

/// Read-only, and others may only read: no writing, deleting or renaming while it is open.
#[cfg(windows)]
fn open_locked(path: &Path) -> io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt;
    const FILE_SHARE_READ: u32 = 1;
    File::options()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .open(path)
}

#[cfg(not(windows))]
fn open_locked(_path: &Path) -> io::Result<File> {
    Err(io::Error::from(io::ErrorKind::Unsupported))
}

// ---- commands -----------------------------------------------------------------------------------

/// The web view gets no say in what is installed: the manifest stays here.
#[derive(Default)]
pub struct UpdateState {
    manifest: std::sync::Mutex<Option<Manifest>>,
    /// The verified download that waits for the confirmation.
    ready: std::sync::Mutex<Option<Prepared>>,
    /// Held while checking, downloading or installing.
    busy: tokio::sync::Mutex<()>,
}

impl UpdateState {
    /// Keeps a verified download; an earlier one is deleted.
    pub fn hold(&self, ready: Prepared) {
        *self.ready() = Some(ready);
    }

    /// Hands out the download, once.
    pub fn take(&self) -> Result<Prepared, Failure> {
        self.ready()
            .take()
            .ok_or_else(|| Failure::other("no update was downloaded"))
    }

    /// Deletes the download, if there is one.
    pub fn discard(&self) {
        *self.ready() = None;
    }

    fn ready(&self) -> MutexGuard<'_, Option<Prepared>> {
        // The slot is only ever replaced as a whole, so a poisoned lock still holds a valid one.
        self.ready.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Allows one update step at a time; the next may start once the returned guard is dropped.
    pub fn only_one(&self) -> Result<tokio::sync::MutexGuard<'_, ()>, Failure> {
        self.busy
            .try_lock()
            .map_err(|_| Failure::other("another update step is running"))
    }
}

#[derive(serde::Serialize)]
pub struct UpdateInfo {
    version: String,
    notes: String,
}

#[tauri::command]
pub async fn check_update(
    app: AppHandle,
    state: State<'_, UpdateState>,
) -> Result<Option<UpdateInfo>, Failure> {
    // Held to the end, so that the manifest cannot change under a running download.
    let _running = state.only_one()?;
    // A download of the earlier manifest must not stay beside the new one.
    state.discard();
    let transport = Https::new().map_err(Failure::other)?;
    let limits = Limits {
        total: CHECK_TIME,
        redirects: MAX_REDIRECTS,
    };
    let url = UPDATES.manifest_url();
    let body = fetch(
        &UPDATES,
        &transport,
        &url,
        MAX_MANIFEST_BYTES,
        limits,
        |_, _| {},
    )
    .await
    .map_err(Failure::other)?;
    let installed = app.package_info().version.to_string();
    let manifest = available_update(&UPDATES, &body, &installed)?;
    let info = manifest.as_ref().map(|m| UpdateInfo {
        version: m.version.clone(),
        notes: m.notes.clone(),
    });
    *state.manifest.lock().map_err(Failure::other)? = manifest;
    Ok(info)
}

/// Downloads and verifies the update; nothing is started until `install_update`.
#[tauri::command]
pub async fn download_update(
    app: AppHandle,
    state: State<'_, UpdateState>,
) -> Result<UpdateInfo, Failure> {
    let _running = state.only_one()?;
    state.discard();
    let manifest = state
        .manifest
        .lock()
        .map_err(Failure::other)?
        .clone()
        .ok_or_else(|| Failure::other("no update was found"))?;

    let transport = Https::new().map_err(Failure::other)?;
    let limits = Limits {
        total: DOWNLOAD_TIME,
        redirects: MAX_REDIRECTS,
    };
    let mut shown = None;
    let data = fetch(
        &UPDATES,
        &transport,
        &manifest.url,
        MAX_INSTALLER_BYTES,
        limits,
        |received, total| {
            let Some(total) = total.filter(|t| *t > 0) else {
                return;
            };
            let percent = received.saturating_mul(100) / total;
            if shown != Some(percent) {
                shown = Some(percent);
                let _ = app.emit("update-progress", percent);
            }
        },
    )
    .await
    .map_err(Failure::other)?;

    let installed = app.package_info().version.to_string();
    let info = UpdateInfo {
        version: manifest.version.clone(),
        notes: manifest.notes.clone(),
    };
    let ready = tauri::async_runtime::spawn_blocking(move || {
        prepare(
            &UPDATES,
            &manifest,
            &data,
            &installed,
            &std::env::temp_dir(),
        )
    })
    .await
    .map_err(Failure::other)??;
    state.hold(ready);
    Ok(info)
}

/// Starts the downloaded installer and ends the app.
#[tauri::command]
pub async fn install_update(
    app: AppHandle,
    state: State<'_, UpdateState>,
) -> Result<(), Failure> {
    let _running = state.only_one()?;
    let ready = state.take()?;
    tauri::async_runtime::spawn_blocking(move || ready.launch())
        .await
        .map_err(Failure::other)??;
    app.exit(0);
    Ok(())
}

#[tauri::command]
pub fn discard_update(state: State<'_, UpdateState>) {
    state.discard();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file_of(size: usize) -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("latest.json");
        fs::write(&file, vec![b'x'; size]).unwrap();
        (dir, file)
    }

    #[test]
    fn an_oversized_document_is_refused_before_it_is_parsed() {
        let (_dir, file) = file_of(MAX_MANIFEST_BYTES + 1);
        assert_eq!(verify_release(&UPDATES, &file), Err("latest.json: too large".into()));
    }

    #[test]
    fn reading_stops_one_byte_after_the_limit() {
        let (_dir, file) = file_of(100);
        assert_eq!(read_limited(&file, 16).unwrap().len(), 17);
    }
}
