// dev-standards-template: update_core.rs v1
//! Shared updater core (dev-standards docs/readme-about-updater.md §3): what decides whether an
//! update is accepted, without network, files, processes or Win32. The original is
//! `templates/updater/` in dev-standards; projects hold an unchanged copy that `ds sync` compares
//! and updates. Do not edit it in a project: everything specific to one goes into [`Config`].
//!
//! ```ignore
//! mod update_core; // needs minisign-verify 0.2 and ed25519-compact 2 (default-features = false)
//! const UPDATES: update_core::Config = update_core::Config::new(
//!     "<OWNER>/<REPO>",
//!     "<app>-release", // ApprovalNamespace in release.config.psd1
//!     include_str!("../assets/updater.pub"),
//!     include_str!("../assets/release-approvers.pub"),
//! );
//! ```
//!
//! Needs Rust 1.88 (`rust-version` in the template's Cargo.toml).
//!
//! A release build without keys does not compile, under two conditions: the [`Config`] is built in
//! a `const`, as above (elsewhere the same check panics when the program runs), and the release
//! profile keeps `debug-assertions = false`, the default (with `true` it counts as a development
//! build, which compiles without keys and then refuses every installation).
//!
//! What stays in the project: HTTPS with TLS 1.2 or later and time limits, calling
//! [`Config::check_address`] for the first address and for every redirect, collecting the body in
//! a [`Download`], and installing only what [`Config::verify_download`] accepted.
//!
//! The core verifies bytes in memory. That the file that runs holds the same bytes is the duty of
//! the project (S3.5 in docs/security.md):
//! 1. Write the file and close the handle that wrote it.
//! 2. Open it for reading only, with a handle that forbids others to write and delete (on Windows
//!    `share_mode` with FILE_SHARE_READ only). A handle that can write makes the start fail with
//!    error 32.
//! 3. Read it through that handle, call `verify_download` again, and start it while the handle is
//!    still open.
//!
//! The handle locks the file, not the path to it: a junction on the way can be pointed at another
//! folder, and the same path then starts another program. A program that runs elevated therefore
//! puts the file in a new folder that only administrators can write, with no link in any part of
//! the path; this also keeps planted DLLs away from the installer. It does all of these steps
//! itself and does not rely on what the program that started it has verified.
//!
//! `--verify-update <latest.json>` of the release workflow runs before the approval exists: it
//! calls [`Config::self_check`], whose result cannot be used for an installation.

#![cfg_attr(rustfmt, rustfmt_skip)] // a project's rustfmt.toml must not change the copy
#![forbid(unsafe_code)]
#![allow(dead_code)]

use std::cmp::Ordering;
use std::collections::HashSet;

/// Platform key inside `platforms`.
pub const PLATFORM_KEY: &str = "windows-x86_64";
/// Largest `latest.json`: the same limit as `ds approve`.
pub const MAX_MANIFEST_BYTES: usize = 1024 * 1024;
/// Largest installer.
pub const MAX_INSTALLER_BYTES: usize = 256 * 1024 * 1024;
const MAX_APPROVERS: usize = 8;

/// What differs between projects. Build it in a `const`.
pub struct Config {
    repo: &'static str,
    namespace: &'static str,
    /// `Ed`, key id (8 bytes), Ed25519 key (32 bytes).
    updater: Option<[u8; 42]>,
    approvers: [[u8; 32]; MAX_APPROVERS],
    approver_count: usize,
}

/// A checked `latest.json`. Only `version` and `sha256` are covered by the approval; `notes` is
/// not signed and must be shown as plain text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Manifest {
    pub version: String,
    pub notes: String,
    pub pub_date: String,
    pub url: String,
    /// minisign signature: the decoded text of four lines.
    pub signature: String,
    pub sha256: String,
    /// Armored OpenPGP signature of the approver.
    pub approval: String,
}

/// The verification steps, in their fixed order; `Version` is the check that the version, which
/// only the approval covers, is newer than the installed one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Minisign,
    Sha256,
    Approval,
    Version,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VerifyError {
    pub step: Step,
    pub reason: String,
}

/// An update that passed every step; only [`Config::verify_download`] makes one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Verified<'a> {
    version: &'a str,
    data: &'a [u8],
}

impl<'a> Verified<'a> {
    pub fn version(&self) -> &'a str {
        self.version
    }

    /// The bytes to install.
    pub fn data(&self) -> &'a [u8] {
        self.data
    }
}

/// The result of [`Config::self_check`]: the signature and the hash fit. Says nothing about the
/// approval or the version and is no [`Verified`].
#[derive(Debug)]
pub struct SelfCheck(());

const MAX_SIGNATURE_BYTES: usize = 16 * 1024;
const MAX_APPROVAL_BYTES: usize = 64 * 1024;
const MAX_NOTES_UNITS: usize = 20_000;
const MAX_JSON_DEPTH: usize = 16;
const MAX_ADDRESS_BYTES: usize = 4096;
const HOSTS: [&str; 3] = ["github.com", "objects.githubusercontent.com", "release-assets.githubusercontent.com"];
/// Wire form of an `ssh-ed25519` key up to the 32 key bytes.
const APPROVER_PREFIX: [u8; 19] = [0, 0, 0, 11, b's', b's', b'h', b'-', b'e', b'd', b'2', b'5', b'5', b'1', b'9', 0, 0, 0, 32];
const BEGIN_ARMOR: &str = "-----BEGIN PGP SIGNATURE-----";
const END_ARMOR: &str = "-----END PGP SIGNATURE-----";

impl Config {
    /// Panics, which in a `const` fails the build: for a malformed repository, namespace or key
    /// file (any line that is neither empty, a `#` comment nor a key), and, in a build without
    /// debug assertions (release), for a key file without a key ("<file name>: no key ...").
    ///
    /// `updater_pub`: a minisign public key file, the same wrapped in base64 (Tauri), or the bare
    /// key line; one Ed25519 key. `approvers_pub`: up to 8 lines `openpgp ssh-ed25519 <base64>`,
    /// optionally followed by a comment.
    pub const fn new(repo: &'static str, namespace: &'static str, updater_pub: &str, approvers_pub: &str) -> Config {
        check_repo(repo.as_bytes());
        check_namespace(namespace.as_bytes());
        let updater = scan_updater(updater_pub.as_bytes(), true);
        if updater.is_none() && !cfg!(debug_assertions) {
            panic!("updater.pub: no key (a release build needs the update signing key)");
        }
        let (approvers, approver_count) = scan_approvers(approvers_pub.as_bytes());
        if approver_count == 0 && !cfg!(debug_assertions) {
            panic!("release-approvers.pub: no key (a release build needs an approver key)");
        }
        Config { repo, namespace, updater, approvers, approver_count }
    }

    /// Whether this build can install updates; without both keys it can only look for them.
    pub const fn can_install(&self) -> bool {
        self.updater.is_some() && self.approver_count > 0
    }

    /// The only address `latest.json` is read from.
    pub fn manifest_url(&self) -> String {
        format!("https://github.com/{}/releases/latest/download/latest.json", self.repo)
    }

    /// Checks one address before it is requested, the first one and every redirect, and splits it
    /// into (host, path with query).
    pub fn check_address<'a>(&self, url: &'a str) -> Result<(&'a str, &'a str), String> {
        let plain = |c: u8| (0x21..=0x7e).contains(&c) && !matches!(c, b'\\' | b'#' | b'"' | b'<' | b'>');
        if url.len() > MAX_ADDRESS_BYTES || !url.bytes().all(plain) {
            return Err("address: too long or not plain ASCII".into());
        }
        let rest = url.strip_prefix("https://").ok_or("address: not https")?;
        let (host, path) = rest.split_at(rest.find('/').ok_or("address: no path")?);
        if !HOSTS.contains(&host) {
            return Err("address: host is not allowed".into());
        }
        if host == "github.com" {
            let prefix = format!("/{}/releases/", self.repo);
            let inside = path.get(..prefix.len()).is_some_and(|p| p.eq_ignore_ascii_case(&prefix));
            if !inside || path.contains("..") || path.contains('%') {
                return Err("address: not a release of this repository".into());
            }
        }
        Ok((host, path))
    }

    /// Reads `latest.json` and returns the update when its version is newer than `current`.
    /// A pre-release counts only with `allow_prerelease` (the user's own choice).
    pub fn available_update(&self, body: &[u8], current: &str, allow_prerelease: bool) -> Result<Option<Manifest>, String> {
        if parse_semver(current).is_none() {
            return Err("current version is not a valid SemVer version".into());
        }
        let manifest = self.parse_manifest(body)?;
        Ok(is_update(&manifest.version, current, allow_prerelease).then_some(manifest))
    }

    /// Reads a published `latest.json`.
    pub fn parse_manifest(&self, body: &[u8]) -> Result<Manifest, String> {
        self.parse(body, true)
    }

    /// For CI only (`--verify-update`): minisign and SHA-256 of the installer against the
    /// `latest.json` that the release workflow staged, which has no approval yet. A document with
    /// an approval is refused: that one goes through [`Config::verify_download`].
    pub fn self_check(&self, body: &[u8], data: &[u8]) -> Result<SelfCheck, String> {
        let manifest = self.parse(body, false)?;
        self.verify_file(&manifest, data).map_err(|e| e.reason)?;
        Ok(SelfCheck(()))
    }

    fn parse(&self, body: &[u8], published: bool) -> Result<Manifest, String> {
        if body.len() > MAX_MANIFEST_BYTES {
            return Err("latest.json: too large".into());
        }
        let text = std::str::from_utf8(body).map_err(|_| "latest.json: not UTF-8")?;
        let mut reader = Reader { b: text.as_bytes(), i: 0 };
        let root = reader.value(0)?;
        reader.ws();
        if reader.i != reader.b.len() {
            return Err("JSON: data after the document".into());
        }
        let root = members(&root, "latest.json")?;
        let platform = members(member(members(member(root, "platforms")?, "platforms")?, PLATFORM_KEY)?, PLATFORM_KEY)?;

        let version = text_of(root, "version")?;
        if parse_semver(version).is_none() {
            return Err("version: not a SemVer version".into());
        }
        let notes = text_of(root, "notes")?;
        if notes.encode_utf16().count() > MAX_NOTES_UNITS || notes.chars().any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t')) {
            return Err("notes: too long or with control characters".into());
        }
        let pub_date = text_of(root, "pub_date")?;
        if !valid_date(pub_date) {
            return Err("pub_date: not YYYY-MM-DDThh:mm:ssZ".into());
        }
        let url = text_of(platform, "url")?;
        let release = format!("https://github.com/{}/releases/download/v{version}/", self.repo);
        let file = url.strip_prefix(&release).unwrap_or("");
        let file_ok = file.len() <= 255
            && file.starts_with(|c: char| c.is_ascii_alphanumeric())
            && file.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'-'));
        if !file_ok {
            return Err("url: not an asset of the release of this version".into());
        }
        let raw = b64_vec(text_of(platform, "signature")?.as_bytes()).ok_or("signature: not base64")?;
        if raw.len() > MAX_SIGNATURE_BYTES {
            return Err("signature: too large".into());
        }
        let signature = String::from_utf8(raw).map_err(|_| "signature: not UTF-8")?;
        check_signature_text(&signature).map_err(|e| format!("signature: {e}"))?;
        let sha256 = text_of(platform, "sha256")?;
        if sha256.len() != 64 || !sha256.bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f')) {
            return Err("sha256: not 64 lowercase hex digits".into());
        }
        let approval = if published {
            let approval = text_of(platform, "approval")?;
            if approval.is_empty() || approval.len() > MAX_APPROVAL_BYTES {
                return Err("approval: empty or too large".into());
            }
            approval
        } else if member(platform, "approval").is_ok() {
            return Err("approval: present, so this is not a document for the self-check".into());
        } else {
            ""
        };
        Ok(Manifest {
            version: version.into(),
            notes: notes.into(),
            pub_date: pub_date.into(),
            url: url.into(),
            signature,
            sha256: sha256.into(),
            approval: approval.into(),
        })
    }

    /// minisign, then SHA-256, then the approval, then that the approved version is an update for
    /// `installed` (same rule as [`Config::available_update`]); stops at the first that fails.
    pub fn verify_download<'a>(&self, manifest: &'a Manifest, data: &'a [u8], installed: &str, allow_prerelease: bool) -> Result<Verified<'a>, VerifyError> {
        let digest = self.verify_file(manifest, data)?;
        self.verify_approval(manifest, &digest)?;
        if !is_update(&manifest.version, installed, allow_prerelease) {
            return Err(fail(Step::Version, "not an update for the installed version"));
        }
        Ok(Verified { version: &manifest.version, data })
    }

    /// minisign, then SHA-256; returns the digest in hex.
    fn verify_file(&self, manifest: &Manifest, data: &[u8]) -> Result<String, VerifyError> {
        let key = self.updater.ok_or_else(|| fail(Step::Minisign, "this build has no update signing key"))?;
        let signature = check_signature_text(&manifest.signature).map_err(|e| fail(Step::Minisign, &e))?;
        let public = minisign_verify::PublicKey::from_base64(&b64_encode(&key));
        let public = public.map_err(|_| fail(Step::Minisign, "bad update signing key"))?;
        public.verify(data, &signature, true).map_err(|_| fail(Step::Minisign, "minisign signature does not match"))?;

        let digest = hex(&sha256(data));
        if digest != manifest.sha256 {
            return Err(fail(Step::Sha256, "SHA-256 does not match latest.json"));
        }
        Ok(digest)
    }

    fn verify_approval(&self, manifest: &Manifest, digest: &str) -> Result<(), VerifyError> {
        let reason = |e: String| fail(Step::Approval, &e);
        if self.approver_count == 0 {
            return Err(fail(Step::Approval, "this build has no approver key"));
        }
        if manifest.approval.is_empty() || manifest.approval.len() > MAX_APPROVAL_BYTES {
            return Err(fail(Step::Approval, "approval is empty or too large"));
        }
        let statement = format!("{}\nversion={}\nsha256={digest}\n", self.namespace, manifest.version);
        let (hash, raw) = read_approval(&manifest.approval, statement.as_bytes()).map_err(reason)?;
        let raw = ed25519_compact::Signature::from_slice(&raw).map_err(|_| fail(Step::Approval, "malformed signature value"))?;
        let signed = self.approvers.iter().take(self.approver_count).any(|k| {
            ed25519_compact::PublicKey::from_slice(k).is_ok_and(|pk| pk.verify(&hash, &raw).is_ok())
        });
        if signed {
            Ok(())
        } else {
            Err(fail(Step::Approval, "not signed by an approver key"))
        }
    }
}

fn fail(step: Step, reason: &str) -> VerifyError {
    VerifyError { step, reason: reason.into() }
}

/// Strictly newer than `installed`; a pre-release only with the user's choice.
fn is_update(version: &str, installed: &str, allow_prerelease: bool) -> bool {
    (allow_prerelease || !version.contains('-')) && compare_versions(version, installed) == Some(Ordering::Greater)
}

/// Collects a response body in memory and enforces the size limit.
pub struct Download {
    max: usize,
    expected: Option<u64>,
    data: Vec<u8>,
}

impl Download {
    /// `expected`: the Content-Length, when there is one.
    pub fn new(max: usize, expected: Option<u64>) -> Result<Download, String> {
        if expected.is_some_and(|n| n > max as u64) {
            return Err("download: announced size is over the limit".into());
        }
        Ok(Download { max, expected, data: Vec::new() })
    }

    pub fn push(&mut self, chunk: &[u8]) -> Result<(), String> {
        let total = self.data.len().checked_add(chunk.len()).filter(|n| *n <= self.max).ok_or("download: over the size limit")?;
        if self.expected.is_some_and(|n| total as u64 > n) {
            return Err("download: more than announced".into());
        }
        self.data.extend_from_slice(chunk);
        Ok(())
    }

    /// The body; an error when it is empty or shorter than announced.
    pub fn finish(self) -> Result<Vec<u8>, String> {
        if self.data.is_empty() || self.expected.is_some_and(|n| n != self.data.len() as u64) {
            return Err("download: empty or incomplete".into());
        }
        Ok(self.data)
    }
}

/// SemVer 2.0.0 precedence; None when either is not `X.Y.Z` or `X.Y.Z-<pre-release>`.
pub fn compare_versions(a: &str, b: &str) -> Option<Ordering> {
    let ((core_a, pre_a), (core_b, pre_b)) = (parse_semver(a)?, parse_semver(b)?);
    Some(core_a.cmp(&core_b).then_with(|| match (pre_a, pre_b) {
        (None, None) => Ordering::Equal,
        (None, Some(_)) => Ordering::Greater,
        (Some(_), None) => Ordering::Less,
        (Some(x), Some(y)) => cmp_pre_release(&x, &y),
    }))
}

pub fn sha256(data: &[u8]) -> [u8; 32] {
    let mut h: [u32; 8] = [0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19];
    let (blocks, tail) = data.as_chunks::<64>();
    let mut last = [0u8; 128];
    let used = pad_tail(&mut last, tail, 64, (data.len() as u128) * 8);
    for block in blocks.iter().chain(last.as_chunks::<64>().0.iter().take(used / 64)) {
        let mut w = [0u32; 64];
        for (x, c) in w.iter_mut().zip(block.as_chunks::<4>().0) {
            *x = u32::from_be_bytes(*c);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for (k, wi) in K256.iter().zip(w) {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let t1 = hh.wrapping_add(s1).wrapping_add((e & f) ^ (!e & g)).wrapping_add(*k).wrapping_add(wi);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let t2 = s0.wrapping_add((a & b) ^ (a & c) ^ (b & c));
            (hh, g, f, e, d, c, b, a) = (g, f, e, d.wrapping_add(t1), c, b, a, t1.wrapping_add(t2));
        }
        for (x, y) in h.iter_mut().zip([a, b, c, d, e, f, g, hh]) {
            *x = x.wrapping_add(y);
        }
    }
    let mut out = [0u8; 32];
    for (o, v) in out.as_chunks_mut::<4>().0.iter_mut().zip(h) {
        o.copy_from_slice(&v.to_be_bytes());
    }
    out
}

pub fn sha512(data: &[u8]) -> [u8; 64] {
    let mut h: [u64; 8] = [
        0x6a09e667f3bcc908, 0xbb67ae8584caa73b, 0x3c6ef372fe94f82b, 0xa54ff53a5f1d36f1,
        0x510e527fade682d1, 0x9b05688c2b3e6c1f, 0x1f83d9abfb41bd6b, 0x5be0cd19137e2179,
    ];
    let (blocks, tail) = data.as_chunks::<128>();
    let mut last = [0u8; 256];
    let used = pad_tail(&mut last, tail, 128, (data.len() as u128) * 8);
    for block in blocks.iter().chain(last.as_chunks::<128>().0.iter().take(used / 128)) {
        let mut w = [0u64; 80];
        for (x, c) in w.iter_mut().zip(block.as_chunks::<8>().0) {
            *x = u64::from_be_bytes(*c);
        }
        for i in 16..80 {
            let s0 = w[i - 15].rotate_right(1) ^ w[i - 15].rotate_right(8) ^ (w[i - 15] >> 7);
            let s1 = w[i - 2].rotate_right(19) ^ w[i - 2].rotate_right(61) ^ (w[i - 2] >> 6);
            w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for (k, wi) in K512.iter().zip(w) {
            let s1 = e.rotate_right(14) ^ e.rotate_right(18) ^ e.rotate_right(41);
            let t1 = hh.wrapping_add(s1).wrapping_add((e & f) ^ (!e & g)).wrapping_add(*k).wrapping_add(wi);
            let s0 = a.rotate_right(28) ^ a.rotate_right(34) ^ a.rotate_right(39);
            let t2 = s0.wrapping_add((a & b) ^ (a & c) ^ (b & c));
            (hh, g, f, e, d, c, b, a) = (g, f, e, d.wrapping_add(t1), c, b, a, t1.wrapping_add(t2));
        }
        for (x, y) in h.iter_mut().zip([a, b, c, d, e, f, g, hh]) {
            *x = x.wrapping_add(y);
        }
    }
    let mut out = [0u8; 64];
    for (o, v) in out.as_chunks_mut::<8>().0.iter_mut().zip(h) {
        o.copy_from_slice(&v.to_be_bytes());
    }
    out
}

pub fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        out.push(char::from(DIGITS[usize::from(b >> 4)]));
        out.push(char::from(DIGITS[usize::from(b & 15)]));
    }
    out
}

// ---- hashing helpers -----------------------------------------------------------------------------

const K256: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

const K512: [u64; 80] = [
    0x428a2f98d728ae22, 0x7137449123ef65cd, 0xb5c0fbcfec4d3b2f, 0xe9b5dba58189dbbc, 0x3956c25bf348b538,
    0x59f111f1b605d019, 0x923f82a4af194f9b, 0xab1c5ed5da6d8118, 0xd807aa98a3030242, 0x12835b0145706fbe,
    0x243185be4ee4b28c, 0x550c7dc3d5ffb4e2, 0x72be5d74f27b896f, 0x80deb1fe3b1696b1, 0x9bdc06a725c71235,
    0xc19bf174cf692694, 0xe49b69c19ef14ad2, 0xefbe4786384f25e3, 0x0fc19dc68b8cd5b5, 0x240ca1cc77ac9c65,
    0x2de92c6f592b0275, 0x4a7484aa6ea6e483, 0x5cb0a9dcbd41fbd4, 0x76f988da831153b5, 0x983e5152ee66dfab,
    0xa831c66d2db43210, 0xb00327c898fb213f, 0xbf597fc7beef0ee4, 0xc6e00bf33da88fc2, 0xd5a79147930aa725,
    0x06ca6351e003826f, 0x142929670a0e6e70, 0x27b70a8546d22ffc, 0x2e1b21385c26c926, 0x4d2c6dfc5ac42aed,
    0x53380d139d95b3df, 0x650a73548baf63de, 0x766a0abb3c77b2a8, 0x81c2c92e47edaee6, 0x92722c851482353b,
    0xa2bfe8a14cf10364, 0xa81a664bbc423001, 0xc24b8b70d0f89791, 0xc76c51a30654be30, 0xd192e819d6ef5218,
    0xd69906245565a910, 0xf40e35855771202a, 0x106aa07032bbd1b8, 0x19a4c116b8d2d0c8, 0x1e376c085141ab53,
    0x2748774cdf8eeb99, 0x34b0bcb5e19b48a8, 0x391c0cb3c5c95a63, 0x4ed8aa4ae3418acb, 0x5b9cca4f7763e373,
    0x682e6ff3d6b2b8a3, 0x748f82ee5defb2fc, 0x78a5636f43172f60, 0x84c87814a1f0ab72, 0x8cc702081a6439ec,
    0x90befffa23631e28, 0xa4506cebde82bde9, 0xbef9a3f7b2c67915, 0xc67178f2e372532b, 0xca273eceea26619c,
    0xd186b8c721c0c207, 0xeada7dd6cde0eb1e, 0xf57d4f7fee6ed178, 0x06f067aa72176fba, 0x0a637dc5a2c898a6,
    0x113f9804bef90dae, 0x1b710b35131c471b, 0x28db77f523047d84, 0x32caab7b40c72493, 0x3c9ebe0a15c9bebc,
    0x431d67c49c100d4c, 0x4cc5d4becb3e42b6, 0x597f299cfc657e2a, 0x5fcb6fab3ad6faec, 0x6c44198c4a475817,
];

/// Puts the unhashed tail, the 0x80 marker and the bit length (the last 8 or 16 bytes) into `last`
/// and returns how many bytes of it make up whole padded blocks. `block` is 64 or 128.
fn pad_tail(last: &mut [u8], tail: &[u8], block: usize, bits: u128) -> usize {
    let len_bytes = block / 8;
    let used = if tail.len() + 1 + len_bytes <= block { block } else { 2 * block };
    last[..tail.len()].copy_from_slice(tail);
    last[tail.len()] = 0x80;
    last[used - len_bytes..used].copy_from_slice(&bits.to_be_bytes()[16 - len_bytes..]);
    used
}

// ---- versions ------------------------------------------------------------------------------------

type Version<'a> = ([u64; 3], Option<Vec<&'a str>>);

fn digits_only(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

fn number_ok(s: &str) -> bool {
    digits_only(s) && (s == "0" || !s.starts_with('0'))
}

/// `X.Y.Z` or `X.Y.Z-<pre-release>`, at most 63 characters, no build metadata.
fn parse_semver(v: &str) -> Option<Version<'_>> {
    if v.len() > 63 {
        return None;
    }
    let (core, pre) = match v.split_once('-') {
        Some((core, pre)) => (core, Some(pre)),
        None => (v, None),
    };
    let mut nums = [0u64; 3];
    let mut parts = core.split('.');
    for n in &mut nums {
        let part = parts.next().filter(|p| number_ok(p))?;
        *n = part.parse().ok()?;
    }
    if parts.next().is_some() {
        return None;
    }
    let ident_ok = |i: &str| {
        !i.is_empty() && i.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') && (!digits_only(i) || number_ok(i))
    };
    let pre = match pre {
        None => None,
        Some(p) => {
            let ids: Vec<&str> = p.split('.').collect();
            Some(ids).filter(|ids| ids.iter().all(|i| ident_ok(i)))
        }
    };
    if pre.is_none() && v.contains('-') {
        return None;
    }
    Some((nums, pre))
}

fn cmp_pre_release(x: &[&str], y: &[&str]) -> Ordering {
    for (i, j) in x.iter().zip(y) {
        let order = match (digits_only(i), digits_only(j)) {
            (true, true) => i.len().cmp(&j.len()).then_with(|| i.cmp(j)),
            (true, false) => Ordering::Less,
            (false, true) => Ordering::Greater,
            (false, false) => i.cmp(j),
        };
        if order != Ordering::Equal {
            return order;
        }
    }
    x.len().cmp(&y.len())
}

/// Exactly `YYYY-MM-DDThh:mm:ssZ` and a real date.
fn valid_date(s: &str) -> bool {
    let b = s.as_bytes();
    let shape = [(4, b'-'), (7, b'-'), (10, b'T'), (13, b':'), (16, b':'), (19, b'Z')];
    if b.len() != 20 || !shape.iter().all(|&(i, c)| b[i] == c) {
        return false;
    }
    let num = |from: usize, to: usize| -> Option<u32> {
        let d = b.get(from..to)?;
        d.iter().all(u8::is_ascii_digit).then(|| d.iter().fold(0, |acc, x| acc * 10 + u32::from(x - b'0')))
    };
    let fields = [num(0, 4), num(5, 7), num(8, 10), num(11, 13), num(14, 16), num(17, 19)];
    let [Some(y), Some(mo), Some(d), Some(h), Some(mi), Some(se)] = fields else {
        return false;
    };
    let leap = y % 4 == 0 && (y % 100 != 0 || y % 400 == 0);
    let days = match mo {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => 0,
    };
    (1..=days).contains(&d) && h < 24 && mi < 60 && se < 60
}

// ---- JSON ----------------------------------------------------------------------------------------

/// Only what the manifest needs is kept: strings and objects.
enum Json {
    Str(String),
    Obj(Vec<(String, Json)>),
    Other,
}

struct Reader<'a> {
    b: &'a [u8],
    i: usize,
}

impl Reader<'_> {
    fn peek(&self) -> Option<u8> {
        self.b.get(self.i).copied()
    }

    fn ws(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\r' | b'\n')) {
            self.i += 1;
        }
    }

    fn skip(&mut self, c: u8) -> bool {
        let found = self.peek() == Some(c);
        self.i += usize::from(found);
        found
    }

    fn word(&mut self, word: &[u8]) -> Result<Json, String> {
        if !self.b.get(self.i..).is_some_and(|rest| rest.starts_with(word)) {
            return Err("JSON: bad value".into());
        }
        self.i += word.len();
        Ok(Json::Other)
    }

    fn value(&mut self, depth: usize) -> Result<Json, String> {
        self.ws();
        match self.peek() {
            Some(b'{' | b'[') if depth >= MAX_JSON_DEPTH => Err("JSON: nested too deeply".into()),
            Some(b'{') => {
                self.i += 1;
                let mut items = Vec::new();
                self.ws();
                if !self.skip(b'}') {
                    loop {
                        self.ws();
                        let name = self.string()?;
                        self.ws();
                        if !self.skip(b':') {
                            return Err("JSON: expected ':'".into());
                        }
                        items.push((name, self.value(depth + 1)?));
                        self.ws();
                        if self.skip(b'}') {
                            break;
                        }
                        if !self.skip(b',') {
                            return Err("JSON: expected ',' or '}'".into());
                        }
                    }
                }
                let mut seen = HashSet::new();
                if !items.iter().all(|(name, _)| seen.insert(name.as_str())) {
                    return Err("JSON: duplicate name".into());
                }
                Ok(Json::Obj(items))
            }
            Some(b'[') => {
                self.i += 1;
                self.ws();
                if !self.skip(b']') {
                    loop {
                        self.value(depth + 1)?;
                        self.ws();
                        if self.skip(b']') {
                            break;
                        }
                        if !self.skip(b',') {
                            return Err("JSON: expected ',' or ']'".into());
                        }
                    }
                }
                Ok(Json::Other)
            }
            Some(b'"') => Ok(Json::Str(self.string()?)),
            Some(b't') => self.word(b"true"),
            Some(b'f') => self.word(b"false"),
            Some(b'n') => self.word(b"null"),
            Some(b'-' | b'0'..=b'9') => self.number().map(|_| Json::Other),
            _ => Err("JSON: unexpected input".into()),
        }
    }

    fn digits(&mut self) -> usize {
        let start = self.i;
        while self.peek().is_some_and(|c| c.is_ascii_digit()) {
            self.i += 1;
        }
        self.i - start
    }

    /// The JSON number grammar; the value itself is not needed.
    fn number(&mut self) -> Result<(), String> {
        self.skip(b'-');
        let ok = match self.peek() {
            Some(b'0') => {
                self.i += 1;
                true
            }
            _ => self.digits() > 0,
        };
        let fraction = !self.skip(b'.') || self.digits() > 0;
        let exponent = !(self.skip(b'e') || self.skip(b'E')) || {
            let _ = self.skip(b'+') || self.skip(b'-');
            self.digits() > 0
        };
        if ok && fraction && exponent {
            Ok(())
        } else {
            Err("JSON: bad number".into())
        }
    }

    /// Four hex digits at `at`.
    fn hex4(&self, at: usize) -> Option<u32> {
        let digits = self.b.get(at..at.checked_add(4)?)?;
        digits.iter().try_fold(0, |acc, &c| Some(acc * 16 + char::from(c).to_digit(16)?))
    }

    /// After `\u`. A surrogate that is not half of a valid pair becomes U+FFFD and the next
    /// escape stays untouched.
    fn unicode(&mut self) -> Result<char, String> {
        let high = self.hex4(self.i).ok_or("JSON: bad \\u escape")?;
        self.i += 4;
        if (0xd800..0xdc00).contains(&high) && self.b.get(self.i..self.i + 2) == Some(b"\\u") {
            if let Some(low) = self.hex4(self.i + 2).filter(|l| (0xdc00..0xe000).contains(l)) {
                self.i += 6;
                return Ok(char::from_u32(0x10000 + ((high - 0xd800) << 10) + (low - 0xdc00)).unwrap_or('\u{fffd}'));
            }
        }
        Ok(char::from_u32(high).unwrap_or('\u{fffd}'))
    }

    fn string(&mut self) -> Result<String, String> {
        if !self.skip(b'"') {
            return Err("JSON: expected a string".into());
        }
        let mut out = String::new();
        loop {
            let start = self.i;
            while let Some(c) = self.peek().filter(|c| !matches!(c, b'"' | b'\\')) {
                if c < 0x20 {
                    return Err("JSON: control character in a string".into());
                }
                self.i += 1;
            }
            out.push_str(std::str::from_utf8(&self.b[start..self.i]).map_err(|_| "JSON: not UTF-8")?);
            let end = self.peek().ok_or("JSON: unterminated string")?;
            self.i += 1;
            if end == b'"' {
                return Ok(out);
            }
            let escape = self.peek().ok_or("JSON: unterminated string")?;
            self.i += 1;
            out.push(match escape {
                b'"' => '"',
                b'\\' => '\\',
                b'/' => '/',
                b'b' => '\u{8}',
                b'f' => '\u{c}',
                b'n' => '\n',
                b'r' => '\r',
                b't' => '\t',
                b'u' => self.unicode()?,
                _ => return Err("JSON: bad escape".into()),
            });
        }
    }
}

fn members<'a>(v: &'a Json, what: &str) -> Result<&'a [(String, Json)], String> {
    match v {
        Json::Obj(items) => Ok(items),
        _ => Err(format!("{what}: not an object")),
    }
}

fn member<'a>(items: &'a [(String, Json)], name: &str) -> Result<&'a Json, String> {
    items.iter().find(|(k, _)| k == name).map(|(_, v)| v).ok_or_else(|| format!("{name}: missing"))
}

fn text_of<'a>(items: &'a [(String, Json)], name: &str) -> Result<&'a str, String> {
    match member(items, name)? {
        Json::Str(s) => Ok(s),
        _ => Err(format!("{name}: not a string")),
    }
}

// ---- base64 --------------------------------------------------------------------------------------

const fn b64_value(c: u8) -> Option<u8> {
    match c {
        b'A'..=b'Z' => Some(c - b'A'),
        b'a'..=b'z' => Some(c - b'a' + 26),
        b'0'..=b'9' => Some(c - b'0' + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    }
}

/// Four characters to up to three bytes. Padding only at the end of the last group, unused bits zero.
const fn b64_group(q: [u8; 4], last: bool) -> Option<([u8; 3], usize)> {
    let mut n = 0u32;
    let mut pad = 0;
    let mut i = 0;
    while i < 4 {
        if q[i] == b'=' {
            if !last || i < 2 {
                return None;
            }
            pad += 1;
        } else if pad > 0 {
            return None;
        } else {
            match b64_value(q[i]) {
                Some(v) => n |= (v as u32) << (18 - 6 * i),
                None => return None,
            }
        }
        i += 1;
    }
    if n & ((1u32 << (8 * pad)) - 1) != 0 {
        return None;
    }
    Some(([(n >> 16) as u8, (n >> 8) as u8, n as u8], 3 - pad))
}

/// Strict decoding of `b[s..e]` into at most N bytes; returns them and their number.
const fn b64_fixed<const N: usize>(b: &[u8], s: usize, e: usize) -> Option<([u8; N], usize)> {
    if (e - s) & 3 != 0 {
        return None;
    }
    let mut out = [0u8; N];
    let mut n = 0;
    let mut i = s;
    while i < e {
        let (bytes, k) = match b64_group([b[i], b[i + 1], b[i + 2], b[i + 3]], i + 4 == e) {
            Some(group) => group,
            None => return None,
        };
        if n + k > N {
            return None;
        }
        let mut j = 0;
        while j < k {
            out[n + j] = bytes[j];
            j += 1;
        }
        n += k;
        i += 4;
    }
    Some((out, n))
}

fn b64_vec(s: &[u8]) -> Option<Vec<u8>> {
    let (groups, rest) = s.as_chunks::<4>();
    if !rest.is_empty() {
        return None;
    }
    let mut out = Vec::with_capacity(groups.len() * 3);
    for (i, q) in groups.iter().enumerate() {
        let (bytes, k) = b64_group(*q, i + 1 == groups.len())?;
        out.extend_from_slice(bytes.get(..k)?);
    }
    Some(out)
}

/// Whole groups of three bytes only (the 42-byte key needs nothing else).
fn b64_encode(b: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for c in b.as_chunks::<3>().0 {
        let n = u32::from(c[0]) << 16 | u32::from(c[1]) << 8 | u32::from(c[2]);
        for k in 0..4 {
            out.push(char::from(ALPHABET[(n >> (18 - 6 * k) & 63) as usize]));
        }
    }
    out
}

// ---- key files, at compile time ------------------------------------------------------------------

const fn is_blank(c: u8) -> bool {
    matches!(c, b' ' | b'\t' | b'\r')
}

const fn line_end(b: &[u8], s: usize) -> usize {
    let mut i = s;
    while i < b.len() && b[i] != b'\n' {
        i += 1;
    }
    i
}

const fn trim(b: &[u8], mut s: usize, mut e: usize) -> (usize, usize) {
    while s < e && is_blank(b[s]) {
        s += 1;
    }
    while e > s && is_blank(b[e - 1]) {
        e -= 1;
    }
    (s, e)
}

/// Whether `b[s..e]` equals `lit` (or, with `prefix`, starts with it).
const fn same(b: &[u8], s: usize, e: usize, lit: &[u8], prefix: bool) -> bool {
    if e - s < lit.len() || (!prefix && e - s != lit.len()) {
        return false;
    }
    let mut i = 0;
    while i < lit.len() {
        if b[s + i] != lit[i] {
            return false;
        }
        i += 1;
    }
    true
}

const fn token_end(b: &[u8], mut s: usize, e: usize) -> usize {
    while s < e && !is_blank(b[s]) {
        s += 1;
    }
    s
}

const fn skip_blank(b: &[u8], mut s: usize, e: usize) -> usize {
    while s < e && is_blank(b[s]) {
        s += 1;
    }
    s
}

const fn check_repo(b: &[u8]) {
    let mut slash = usize::MAX;
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        if c == b'/' && slash == usize::MAX {
            slash = i;
        } else if !(c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'-')) {
            panic!("repo: must be <owner>/<name> with letters, digits, '.', '_' and '-'");
        }
        i += 1;
    }
    if slash == usize::MAX || slash == 0 || slash + 1 == b.len() {
        panic!("repo: must be <owner>/<name>");
    }
    let (len, owner_dots) = (b.len(), same(b, 0, slash, b".", false) || same(b, 0, slash, b"..", false));
    if owner_dots || same(b, slash + 1, len, b".", false) || same(b, slash + 1, len, b"..", false) {
        panic!("repo: a part is '.' or '..'");
    }
}

const fn check_namespace(b: &[u8]) {
    let mut i = 0;
    while i < b.len() {
        if !matches!(b[i], b'a'..=b'z' | b'0'..=b'9' | b'-') {
            panic!("namespace: only a-z, 0-9 and '-'");
        }
        i += 1;
    }
    if b.is_empty() {
        panic!("namespace: empty");
    }
}

/// The 42 key bytes of updater.pub. Lines: empty, `#`, `untrusted comment:` (which needs a key
/// line) and one key line; the key line may instead hold the whole file in base64 (`wrapped`).
const fn scan_updater(b: &[u8], wrapped: bool) -> Option<[u8; 42]> {
    let mut key: Option<[u8; 42]> = None;
    let mut comments = 0;
    let mut pos = 0;
    while pos < b.len() {
        let end = line_end(b, pos);
        let (s, e) = trim(b, pos, end);
        pos = end + 1;
        if s == e || b[s] == b'#' {
            continue;
        }
        if same(b, s, e, b"untrusted comment:", true) {
            comments += 1;
            continue;
        }
        if key.is_some() {
            panic!("updater.pub: more than one key");
        }
        match b64_fixed::<512>(b, s, e) {
            Some((d, 42)) => {
                if d[0] != b'E' || d[1] != b'd' {
                    panic!("updater.pub: not a minisign public key (Ed)");
                }
                let mut k = [0u8; 42];
                let mut i = 0;
                while i < 42 {
                    k[i] = d[i];
                    i += 1;
                }
                key = Some(k);
            }
            Some((d, n)) if wrapped => {
                key = scan_updater(d.split_at(n).0, false);
                if key.is_none() {
                    panic!("updater.pub: no key inside the base64 text");
                }
            }
            _ => panic!("updater.pub: malformed line"),
        }
    }
    if comments > 0 && key.is_none() {
        panic!("updater.pub: a comment without a key");
    }
    key
}

/// The keys of release-approvers.pub: lines `openpgp ssh-ed25519 <base64 blob>` and anything after.
const fn scan_approvers(b: &[u8]) -> ([[u8; 32]; MAX_APPROVERS], usize) {
    let mut keys = [[0u8; 32]; MAX_APPROVERS];
    let mut count = 0;
    let mut pos = 0;
    while pos < b.len() {
        let end = line_end(b, pos);
        let (s, e) = trim(b, pos, end);
        pos = end + 1;
        if s == e || b[s] == b'#' {
            continue;
        }
        let a1 = token_end(b, s, e);
        let s2 = skip_blank(b, a1, e);
        let a2 = token_end(b, s2, e);
        let s3 = skip_blank(b, a2, e);
        let a3 = token_end(b, s3, e);
        if !same(b, s, a1, b"openpgp", false) || !same(b, s2, a2, b"ssh-ed25519", false) {
            panic!("release-approvers.pub: a line must start with 'openpgp ssh-ed25519'");
        }
        let blob = match b64_fixed::<51>(b, s3, a3) {
            Some((d, 51)) => d,
            _ => panic!("release-approvers.pub: malformed key"),
        };
        let mut key = [0u8; 32];
        let mut i = 0;
        while i < 51 {
            if i < 19 {
                if blob[i] != APPROVER_PREFIX[i] {
                    panic!("release-approvers.pub: not an ssh-ed25519 key");
                }
            } else {
                key[i - 19] = blob[i];
            }
            i += 1;
        }
        let mut j = 0;
        while j < count {
            let mut k = 0;
            let mut equal = true;
            while k < 32 {
                equal = equal && keys[j][k] == key[k];
                k += 1;
            }
            if equal {
                panic!("release-approvers.pub: the same key twice");
            }
            j += 1;
        }
        if count == MAX_APPROVERS {
            panic!("release-approvers.pub: more than 8 keys");
        }
        keys[count] = key;
        count += 1;
    }
    (keys, count)
}

// ---- signatures ----------------------------------------------------------------------------------

/// The four-line minisign text: size, line count, comments and encoding.
fn check_signature_text(text: &str) -> Result<minisign_verify::Signature, String> {
    if text.len() > MAX_SIGNATURE_BYTES {
        return Err("minisign text: too large".into());
    }
    let lines: Vec<&str> = text.lines().collect();
    let &[first, _, third, _] = lines.as_slice() else {
        return Err("minisign text: not four lines".into());
    };
    if !first.starts_with("untrusted comment:") || !third.starts_with("trusted comment: ") {
        return Err("minisign text: missing comment".into());
    }
    minisign_verify::Signature::decode(text).map_err(|_| "minisign text: malformed".to_string())
}

struct Take<'a>(&'a [u8]);

impl<'a> Take<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        let (head, tail) = self.0.split_at_checked(n).ok_or("approval: truncated")?;
        self.0 = tail;
        Ok(head)
    }

    fn byte(&mut self) -> Result<u8, String> {
        Ok(self.take(1)?[0])
    }

    fn u16(&mut self) -> Result<usize, String> {
        let b = self.take(2)?;
        Ok(usize::from(b[0]) << 8 | usize::from(b[1]))
    }
}

/// The binary data of the armor: BEGIN line first, END line last, nothing outside, optional
/// headers up to an empty line, optional `=` checksum line (not needed: the signature covers it).
fn dearmor(armored: &str) -> Result<Vec<u8>, String> {
    let lines: Vec<&str> = armored.lines().collect();
    let [first, middle @ .., last] = lines.as_slice() else {
        return Err("approval: not an armor".into());
    };
    if *first != BEGIN_ARMOR || *last != END_ARMOR {
        return Err("approval: not an OpenPGP signature armor".into());
    }
    let blank = middle.iter().position(|l| l.is_empty()).ok_or("approval: no empty line after the headers")?;
    let mut data = middle.get(blank + 1..).unwrap_or(&[]);
    if let Some((checksum, rest)) = data.split_last() {
        if checksum.starts_with('=') {
            data = rest;
        }
    }
    b64_vec(data.concat().as_bytes()).ok_or_else(|| "approval: not base64".to_string())
}

/// Checks the structure of an armored OpenPGP detached signature over `message` and returns the
/// digest that was signed and the raw 64-byte Ed25519 signature.
fn read_approval(armored: &str, message: &[u8]) -> Result<(Vec<u8>, [u8; 64]), String> {
    let raw = dearmor(armored)?;
    let mut r = Take(&raw);
    let header = r.byte()?;
    let (tag, len) = if header & 0xc0 == 0xc0 {
        let first = usize::from(r.byte()?);
        let len = match first {
            0..=191 => first,
            192..=223 => ((first - 192) << 8) + usize::from(r.byte()?) + 192,
            255 => r.take(4)?.iter().fold(0, |acc, &x| acc << 8 | usize::from(x)),
            _ => return Err("approval: partial packet length".into()),
        };
        (header & 0x3f, len)
    } else if header & 0xc0 == 0x80 {
        let n = match header & 3 {
            0 => 1,
            1 => 2,
            2 => 4,
            _ => return Err("approval: indeterminate packet length".into()),
        };
        ((header >> 2) & 0x0f, r.take(n)?.iter().fold(0, |acc, &x| acc << 8 | usize::from(x)))
    } else {
        return Err("approval: bad packet header".into());
    };
    let body = r.take(len)?;
    if tag != 2 || !r.0.is_empty() {
        return Err("approval: not exactly one signature packet".into());
    }

    let mut r = Take(body);
    let (version, kind, algo, hash) = (r.byte()?, r.byte()?, r.byte()?, r.byte()?);
    if version != 4 || kind != 0 {
        return Err("approval: not a version 4 binary signature".into());
    }
    let hashed_len = r.u16()?;
    r.take(hashed_len)?;
    let hashed = body.get(..6 + hashed_len).ok_or("approval: truncated")?;
    let unhashed_len = r.u16()?;
    r.take(unhashed_len)?;
    let left = r.take(2)?;
    let mut signature = [0u8; 64];
    match algo {
        // EdDSA: two MPIs, r and s; leading zero bytes may be missing.
        22 => {
            for half in signature.as_chunks_mut::<32>().0 {
                let bits = r.u16()?;
                let v = r.take(bits.div_ceil(8))?;
                32usize.checked_sub(v.len()).and_then(|at| half.get_mut(at..)).ok_or("approval: malformed EdDSA value")?.copy_from_slice(v);
            }
        }
        27 => signature.copy_from_slice(r.take(64)?),
        _ => return Err("approval: not an Ed25519 signature".into()),
    }
    if !r.0.is_empty() {
        return Err("approval: data after the signature".into());
    }

    let mut signed = message.to_vec();
    signed.extend_from_slice(hashed);
    signed.extend_from_slice(&[4, 0xff]);
    signed.extend_from_slice(&(hashed.len() as u32).to_be_bytes());
    let digest = match hash {
        8 => sha256(&signed).to_vec(),
        10 => sha512(&signed).to_vec(),
        _ => return Err("approval: hash is not SHA-256 or SHA-512".into()),
    };
    if digest.get(..2) != Some(left) {
        return Err("approval: does not match this release".into());
    }
    Ok((digest, signature))
}
