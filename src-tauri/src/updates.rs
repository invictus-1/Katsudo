//! Updates. Once a day (unless that is turned off in Settings), and whenever you press "Check
//! for updates", Katsudō asks GitHub which release is newest; nothing about you or your data
//! is sent, only the request itself. Nothing installs by itself. Installing downloads that release's installer and its signature, checks
//! the signature against the key built into Katsudō (so a tampered download is refused), and
//! that it was signed as the very version on offer (so an older signed installer can't be
//! passed off as the new one), then starts the installer, which upgrades in place and keeps
//! your data.

use crate::problem_list::Problem;
use crate::problems::Detail;
use crate::trouble::{note, quietly, unnoted, web};
use crate::words::{fill, tr};
use anyhow::{anyhow, Context, Result};
use base64::Engine;
use serde::Serialize;
use std::io::Read;
use std::path::Path;
use std::sync::Mutex;

const LATEST: &str = "https://api.github.com/repos/invictus-1/Katsudo/releases/latest";
/// The public half of the key releases are signed with (minisign, as written by
/// `tauri signer generate`). The private half never leaves the release machine.
const PUBLIC_KEY: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBrZXk6IDVFNzRGOUYyQjAzOTgwMjAKUldRZ2dEbXc4dmwwWHV2cjJRNEp2SVVCcy9ML1plMW1HWjR4My90RG1zSm5xQ3hWRjJRWDUxY04K";
const MAX_INSTALLER: u64 = 200 * 1024 * 1024;

#[derive(Serialize, Clone, Debug)]
pub struct Update {
    pub current: String,
    pub latest: String,
    pub newer: bool,
    /// The release page.
    pub url: String,
    pub notes: String,
    #[serde(skip)]
    installer: Option<(String, String)>, // (installer url, signature url)
    pub size: u64,
}

/// The newest release a check found, for the status bar and the notice.
pub static AVAILABLE: Mutex<Option<String>> = Mutex::new(None);

fn agent() -> Result<ureq::Agent> {
    let tls = native_tls::TlsConnector::new()?;
    Ok(ureq::AgentBuilder::new()
        .tls_connector(std::sync::Arc::new(tls))
        // Per connect and per read: a whole-request limit fails the installer on a slow line.
        .timeout_connect(std::time::Duration::from_secs(30))
        .timeout_read(std::time::Duration::from_secs(30))
        .timeout_write(std::time::Duration::from_secs(30))
        .user_agent(concat!("Katsudo/", env!("CARGO_PKG_VERSION")))
        .build())
}

fn version(v: &str) -> Vec<u64> {
    v.trim_start_matches('v').split(['.', '-']).take(3).map(|p| p.parse().unwrap_or(0)).collect()
}

/// Is `a` a later version than `b`?
pub fn later(a: &str, b: &str) -> bool {
    version(a) > version(b)
}

/// How long between the checks Katsudō makes by itself. A day, with slack: a PC switched on
/// at nine every morning is asked every morning.
const EVERY: i64 = 20 * 3600;

/// Is such a check due? Also when the last one is dated in the future (the clock was set back).
pub fn due(last: i64, now: i64) -> bool {
    now - last >= EVERY || last > now
}

pub fn check() -> Result<Update> {
    let current = env!("CARGO_PKG_VERSION").to_string();
    let r: serde_json::Value = agent()?
        .get(LATEST)
        .set("Accept", "application/vnd.github+json")
        .call()
        .map_err(|e| web(fill("Couldn't reach GitHub ({error}).", &[("error", &e)]), &e))?
        .into_json()?;
    let latest = r["tag_name"].as_str().unwrap_or("").trim_start_matches('v').to_string();
    let assets = r["assets"].as_array().cloned().unwrap_or_default();
    let find = |suffix: &str| assets.iter().find(|a| a["name"].as_str().is_some_and(|n| n.starts_with("Katsudo-Setup-") && n.ends_with(suffix))).cloned();
    let exe = find(".exe");
    let sig = find(".exe.sig");
    let installer = match (&exe, &sig) {
        (Some(e), Some(s)) => Some((e["browser_download_url"].as_str().unwrap_or("").to_string(), s["browser_download_url"].as_str().unwrap_or("").to_string())),
        _ => None,
    };
    let update = Update {
        newer: later(&latest, &current),
        current,
        url: r["html_url"].as_str().unwrap_or("https://github.com/invictus-1/Katsudo/releases/latest").to_string(),
        notes: r["body"].as_str().unwrap_or("").to_string(),
        size: exe.as_ref().and_then(|e| e["size"].as_u64()).unwrap_or(0),
        installer,
        latest,
    };
    *AVAILABLE.lock().unwrap() = update.newer.then(|| update.latest.clone());
    Ok(update)
}

fn download(agent: &ureq::Agent, url: &str, limit: u64) -> Result<Vec<u8>> {
    let res = agent.get(url).call().map_err(|e| web(fill("Download failed ({error}).", &[("error", &e)]), &e))?;
    let mut out = Vec::new();
    res.into_reader().take(limit + 1).read_to_end(&mut out)?;
    if out.len() as u64 > limit {
        return Err(anyhow!(tr("The download is larger than an installer should be.")));
    }
    Ok(out)
}

/// Check `data` against a signature file written by `tauri signer sign` (base64 of minisign's).
/// Returns the signature's trusted comment, which the key signs along with the file.
pub fn verify(data: &[u8], signature_b64: &str) -> Result<String> {
    let b64 = base64::engine::general_purpose::STANDARD;
    let key_text = String::from_utf8(b64.decode(PUBLIC_KEY)?)?;
    let key_line = key_text.lines().last().context("public key")?;
    let key = minisign_verify::PublicKey::from_base64(key_line).map_err(|e| anyhow!("public key: {e}"))?;
    let sig_text = String::from_utf8(b64.decode(signature_b64.trim())?)?;
    let sig = minisign_verify::Signature::decode(&sig_text).map_err(|e| anyhow!("signature: {e}"))?;
    key.verify(data, &sig, false).map_err(|_| anyhow!(tr("The download's signature doesn't match Katsudō's key. It was not installed.")))?;
    Ok(sig.trusted_comment().to_string())
}

/// The version a signature was made for. `tauri signer sign` writes the signed file's name
/// into the trusted comment ("timestamp:…\tfile:Katsudo-Setup-1.2.3.exe"), so the signature
/// says which release it belongs to, not only that the file is ours.
pub fn signed_version(comment: &str) -> Option<&str> {
    comment.split('\t').find_map(|part| part.trim().strip_prefix("file:"))?.strip_prefix("Katsudo-Setup-")?.strip_suffix(".exe")
}

/// A release's installer: signed by Katsudō's key, as exactly the version on offer, and that
/// version is later than this one. Without this, anyone able to change what a release serves
/// could hand out an old installer with its own (genuine) signature and roll you back.
fn verify_release(data: &[u8], signature_b64: &str, latest: &str) -> Result<()> {
    let comment = verify(data, signature_b64)?;
    match signed_version(&comment) {
        Some(v) if v == latest && later(v, env!("CARGO_PKG_VERSION")) => Ok(()),
        _ => Err(anyhow!(fill("That download is signed by Katsudō, but not as version {version}. It was not installed.", &[("version", &latest)]))),
    }
}

/// Says in the problem log that a download was refused, so that it isn't noted as one that failed as well.
fn refused(e: anyhow::Error) -> anyhow::Error {
    note(Problem::UpdateRefused, Detail::None);
    unnoted(e.to_string())
}

/// Download the newest release's installer, check its signature, and start it. `keep` gets the file's name before it
/// starts: it still runs when Katsudō closes for it, so the next Katsudō takes it away (`retire`).
pub fn install(tmp: &Path, keep: impl FnOnce(&str)) -> Result<()> {
    let update = check()?;
    if !update.newer {
        return Err(unnoted(tr("You already have the newest version.")));
    }
    let (exe_url, sig_url) = update.installer.clone().context("That release has no signed installer yet; get it from the release page.")?;
    let agent = agent()?;
    let sig = String::from_utf8(download(&agent, &sig_url, 64 * 1024)?)?;
    let exe = download(&agent, &exe_url, MAX_INSTALLER)?;
    verify_release(&exe, &sig, &update.latest).map_err(refused)?;
    std::fs::create_dir_all(tmp)?;
    let mut download = crate::backup::Staged::reserve(tmp, "exe")?;
    let started = (|| -> Result<()> {
        use std::io::Write;
        download.owner.write_all(&exe)?;
        download.owner.sync_all()?;
        #[cfg(windows)]
        let _held = hold_download(&mut download, |bytes| verify_release(bytes, &sig, &update.latest).map_err(refused))?;
        keep(&download.path.file_name().unwrap_or_default().to_string_lossy());
        quietly(|| std::process::Command::new(&download.path).spawn()).context("starting the installer")?;
        Ok(())
    })();
    started.inspect_err(|_| download.discard())
}

/// Takes away the setup of an earlier update, by the name Katsudō noted for it. Nothing else in the folder is touched:
/// only a plain file named as `install` names them. True when there is nothing more to do.
pub fn retire(tmp: &Path, name: &str) -> bool {
    let file = tmp.join(name);
    // The folder itself could be a link to somewhere else.
    if !setup_name(name) || !std::fs::symlink_metadata(tmp).is_ok_and(|m| m.is_dir()) || !std::fs::symlink_metadata(&file).is_ok_and(|m| m.is_file()) {
        return true;
    }
    std::fs::remove_file(&file).is_ok()
}

/// Exactly the name `install` gives a setup: katsudo-<process>-<time>-<count>.exe.
fn setup_name(name: &str) -> bool {
    let Some(rest) = name.strip_prefix("katsudo-").and_then(|n| n.strip_suffix(".exe")) else { return false };
    let parts: Vec<_> = rest.split('-').collect();
    parts.len() == 3 && parts.iter().all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
}

/// The setups that versions up to 1.9.2 left, one for each update. Only those older than a day.
pub fn sweep(tmp: &Path) {
    const DAY: std::time::Duration = std::time::Duration::from_secs(24 * 3600);
    if !std::fs::symlink_metadata(tmp).is_ok_and(|m| m.is_dir()) {
        return;
    }
    for file in std::fs::read_dir(tmp).into_iter().flatten().flatten() {
        let old = || file.metadata().and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().is_ok_and(|age| age > DAY));
        if let Some(name) = file.file_name().to_str().filter(|n| setup_name(n) && old()) {
            retire(tmp, name);
        }
    }
}

#[cfg(all(test, windows))]
#[test]
fn setups_of_earlier_updates_are_swept_and_nothing_else() -> Result<()> {
    let tmp = std::env::temp_dir().join(format!("katsudo-sweep-{}", std::process::id()));
    std::fs::create_dir_all(tmp.join("katsudo-7-8-9.exe"))?; // a folder with such a name
    let old = std::time::SystemTime::now() - std::time::Duration::from_secs(25 * 3600);
    let put = |name: &str, then| -> Result<()> {
        std::fs::write(tmp.join(name), "x")?;
        Ok(std::fs::File::options().write(true).open(tmp.join(name))?.set_modified(then)?)
    };
    let stay = ["katsudo-1-2.exe", "katsudo-1-2-3.db", "katsudo-1-2-3-4.exe", "katsudo-1-2-x.exe", "katsudo-1--3.exe", "mine.exe"];
    for name in stay { put(name, old)?; }
    put("katsudo-1-2-3.exe", old)?;
    put("katsudo-4-5-6.exe", std::time::SystemTime::now())?;
    sweep(&tmp);
    assert!(!tmp.join("katsudo-1-2-3.exe").exists());
    assert!(tmp.join("katsudo-4-5-6.exe").exists() && tmp.join("katsudo-7-8-9.exe").exists());
    assert!(stay.iter().all(|n| tmp.join(n).exists()));
    std::fs::remove_dir_all(&tmp)?;
    Ok(())
}

#[cfg(all(test, windows))]
#[test]
fn only_the_setup_of_the_last_update_is_taken_away() -> Result<()> {
    use std::os::windows::fs::OpenOptionsExt;
    let tmp = std::env::temp_dir().join(format!("katsudo-retire-{}", std::process::id()));
    std::fs::create_dir_all(&tmp)?;
    let name = crate::backup::Staged::reserve(&tmp, "exe")?.path.file_name().unwrap().to_string_lossy().into_owned();
    let others = ["katsudo-1-2-3.exe", "katsudo-1-2-3.db", "mine.exe"];
    for o in others { std::fs::write(tmp.join(o), "x")?; }
    for wrong in ["mine.exe", "katsudo-1-2-3.db", "..\\katsudo-1-2-3.exe", "katsudo-..\\mine.exe", ""] { assert!(retire(&tmp, wrong)); }
    // The setup is still open: again later.
    let held = std::fs::File::options().read(true).share_mode(1).open(tmp.join(&name))?;
    assert!(!retire(&tmp, &name));
    drop(held);
    assert!(retire(&tmp, &name) && !tmp.join(&name).exists());
    assert!(others.iter().all(|o| tmp.join(o).exists()));
    std::fs::remove_dir_all(&tmp)?;
    Ok(())
}

#[cfg(windows)]
fn hold_download(download: &mut crate::backup::Staged, check: impl FnOnce(&[u8]) -> Result<()>) -> Result<std::fs::File> {
    use std::os::windows::fs::OpenOptionsExt;
    // Keep an identity handle continuously, but give up write access before
    // denying writes and renames through the final check and process creation.
    let read = std::fs::File::open(&download.path)?;
    if !download.owns(&read) {
        return Err(anyhow!(tr("The downloaded file changed.")));
    }
    download.owner = read;
    let mut held = std::fs::File::options().read(true).share_mode(1).open(&download.path)?;
    if !download.owns(&held) {
        return Err(anyhow!(tr("The downloaded file changed.")));
    }
    let mut bytes = Vec::new();
    Read::by_ref(&mut held).take(MAX_INSTALLER + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_INSTALLER {
        return Err(anyhow!(tr("The downloaded file is too large.")));
    }
    check(&bytes)?;
    Ok(held)
}

#[cfg(all(test, windows))]
#[test]
fn a_refusal_releases_the_lock_and_checks_the_original_file() -> Result<()> {
    use std::io::Write;
    let mut item = crate::backup::Staged::reserve(&std::env::temp_dir(), "sample")?;
    item.owner.write_all(b"test")?;
    let refused = hold_download(&mut item, |bytes| {
        assert_eq!(bytes, b"test");
        Err(anyhow!("refused"))
    });
    assert_eq!(refused.unwrap_err().to_string(), "refused");
    let reopened = std::fs::File::options().write(true).open(&item.path)?;
    assert!(item.owns(&reopened));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_check_is_due_once_a_day() {
        let now = 1_800_000_000;
        assert!(due(0, now)); // never checked
        assert!(!due(now - 3600, now));
        assert!(due(now - 21 * 3600, now));
        assert!(due(now + 86_400, now)); // the clock was set back
    }

    #[test]
    fn versions_compare() {
        assert!(later("1.0.0", "0.19.0"));
        assert!(later("v1.0.1", "1.0.0"));
        assert!(!later("0.19.0", "0.19.0"));
        assert!(!later("0.9.9", "0.19.0"));
    }

    #[test]
    fn bad_signatures_are_refused() {
        assert!(verify(b"anything", "bm90IGEgc2lnbmF0dXJl").is_err());
        assert!(verify_release(b"anything", "bm90IGEgc2lnbmF0dXJl", "99.0.0").is_err());
    }

    #[test]
    fn a_signature_names_its_version() {
        assert_eq!(signed_version("timestamp:1793744388\tfile:Katsudo-Setup-1.0.3.exe"), Some("1.0.3"));
        assert_eq!(signed_version("file:Katsudo-Setup-2.10.0.exe"), Some("2.10.0"));
        // Not an installer of ours, or no file named at all.
        assert_eq!(signed_version("timestamp:1793744388\tfile:other.exe"), None);
        assert_eq!(signed_version("timestamp:1793744388"), None);
        assert_eq!(signed_version(""), None);
    }
}
