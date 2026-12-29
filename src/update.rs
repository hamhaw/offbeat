// Finds new versions of Offbeat on our GitHub page, and installs them.
//
// We look when Offbeat starts, and then once a day, unless you turn that off in the
// settings. Nothing is
// downloaded or installed until you click Update. Then:
//   1. We download the installer, and check that it arrived in one piece.
//   2. We open a copy of ourselves, the helper, and quit. Windows can't replace a
//      program that's open.
//   3. The helper runs the installer, deletes it, and opens Offbeat again.
//   4. Offbeat deletes the helper.

use std::cell::RefCell;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::Duration;

use windows::Data::Json::JsonObject;
use windows::Security::Cryptography::Core::HashAlgorithmProvider;
use windows::Security::Cryptography::CryptographicBuffer;
use windows::Win32::Foundation::{E_FAIL, HWND};
use windows::core::{Error, Result, h};

use crate::account;
use crate::app::UPDATE_NEWS;
use crate::settings;
use crate::window::{is_fullscreen, notifier};

/// The version we are. It comes from Cargo.toml.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
/// The page about the newest version.
pub const NEWEST_PAGE: &str = "https://github.com/hamhaw/offbeat/releases/latest";

/// The same, made for apps to read.
const NEWEST: &str = "https://api.github.com/repos/hamhaw/offbeat/releases/latest";
/// We only download installers from here.
const DOWNLOADS: &str = "https://github.com/hamhaw/offbeat/releases/download/";

/// Don't get in the way while your PC is still starting.
const FIRST_WAIT: Duration = Duration::from_secs(30);
const DAY: Duration = Duration::from_secs(24 * 60 * 60);
const GAME_WAIT: Duration = Duration::from_secs(60);

// The files we need for a moment, in Windows' folder for those.
const FOLDER: &str = "Offbeat update";
const INSTALLER: &str = "offbeat.msi";
const HELPER: &str = "offbeat-helper.exe";
/// How many times to try deleting them, once a second. The helper may still be
/// closing.
const CLEAN_TRIES: u32 = 10;

/// Our word for "install this", which only the helper is started with.
pub const INSTALL: &str = "install-update";
/// And for "the update didn't work", which the helper starts Offbeat with.
pub const FAILED: &str = "update-failed";

/// The installer's numbers for "done", and "done, but restart your PC some time".
const DONE: [i32; 2] = [0, 3010];

/// A newer version than this one.
#[derive(Clone, Debug, PartialEq)]
struct Release {
    version: String,
    address: String,
    /// What you get by scrambling the right file. If ours gives something else,
    /// it isn't the same file.
    fingerprint: String,
}

/// What the settings show about updates.
#[derive(Clone, Debug, PartialEq)]
pub enum Shown {
    /// Nothing new, with a message about it, or empty.
    Nothing(String),
    Checking,
    /// There's a newer version. The message says what went wrong, or is empty.
    Ready {
        version: String,
        message: String,
    },
    Installing,
}

enum News {
    /// What we found. `by_hand` means that you asked, so you want to hear it even
    /// if it didn't work.
    Checked {
        by_hand: bool,
        found: Result<Option<Release>>,
    },
    /// The helper has started, or not.
    Installing(Result<()>),
}

#[derive(Default)]
struct Update {
    release: Option<Release>,
    is_checking: bool,
    is_installing: bool,
    message: String,
    // The hidden window from app.rs, which hears about news.
    window: HWND,
    outbox: Option<Sender<News>>,
    news: Option<Receiver<News>>,
}

thread_local! {
    static UPDATE: RefCell<Update> = RefCell::default();
}

/// Cleans up after the last update, and looks for new versions: now, and then once a
/// day. `window` hears about it.
pub fn start(window: HWND) {
    let (outbox, news) = mpsc::channel();
    let has_failed = std::env::args().nth(1).as_deref() == Some(FAILED);
    UPDATE.with_borrow_mut(|update| {
        update.window = window;
        update.outbox = Some(outbox.clone());
        update.news = Some(news);
        if has_failed {
            update.message = "The update didn't work, so you still have this version.".into();
        }
    });
    let notify = notifier(window, UPDATE_NEWS);
    thread::spawn(move || {
        clean_up();
        thread::sleep(FIRST_WAIT);
        loop {
            // Never use the internet while you're in a game.
            while is_fullscreen() {
                thread::sleep(GAME_WAIT);
            }
            if settings::checks_for_updates() {
                let by_hand = false;
                let found = find();
                if outbox.send(News::Checked { by_hand, found }).is_err() {
                    return;
                }
                notify();
            }
            thread::sleep(DAY);
        }
    });
}

/// Looks for a new version now.
pub fn check() {
    UPDATE.with_borrow_mut(|update| {
        if update.is_checking || update.is_installing {
            return;
        }
        update.is_checking = true;
        update.message.clear();
        update.work(|| News::Checked {
            by_hand: true,
            found: find(),
        });
    });
}

/// Downloads the new version, and installs it.
pub fn install() {
    UPDATE.with_borrow_mut(|update| {
        let Some(release) = update.release.clone() else {
            return;
        };
        if update.is_checking || update.is_installing {
            return;
        }
        update.is_installing = true;
        update.message.clear();
        update.work(move || {
            let started = prepare(&release);
            if started.is_err() {
                clean_up();
            }
            News::Installing(started)
        });
    });
}

/// Deals with news. Says whether Offbeat has to quit, so that it can be replaced.
pub fn receive() -> bool {
    UPDATE.with_borrow_mut(|update| {
        let mut has_to_quit = false;
        while let Some(news) = update.news.as_ref().and_then(|news| news.try_recv().ok()) {
            has_to_quit |= update.hear(news);
        }
        has_to_quit
    })
}

pub fn shown() -> Shown {
    UPDATE.with_borrow(Update::shown)
}

/// Whether there's a new version for you.
pub fn is_ready() -> bool {
    UPDATE.with_borrow(|update| update.release.is_some())
}

/// Whether the installer would replace this copy of Offbeat. It wouldn't if you
/// built it yourself, for example.
pub fn can_install() -> bool {
    let program = std::env::current_exe().unwrap_or_default();
    is_in(&program, &settings::install_folder())
}

impl Update {
    fn work(&self, work: impl FnOnce() -> News + Send + 'static) {
        let Some(outbox) = self.outbox.clone() else {
            return;
        };
        let notify = notifier(self.window, UPDATE_NEWS);
        thread::spawn(move || {
            let _ = outbox.send(work());
            notify();
        });
    }

    fn hear(&mut self, news: News) -> bool {
        match news {
            News::Checked { by_hand, found } => {
                if by_hand {
                    self.is_checking = false;
                }
                match found {
                    Ok(release) => {
                        if by_hand && release.is_none() {
                            self.message = "You have the newest version.".into();
                        }
                        self.release = release;
                    }
                    Err(error) if by_hand => self.message = error.message(),
                    Err(_) => {} // you didn't ask, so don't bother you
                }
                false
            }
            News::Installing(Ok(())) => true,
            News::Installing(Err(error)) => {
                self.is_installing = false;
                self.message = error.message();
                false
            }
        }
    }

    fn shown(&self) -> Shown {
        let message = self.message.clone();
        match &self.release {
            _ if self.is_installing => Shown::Installing,
            _ if self.is_checking => Shown::Checking,
            Some(release) => Shown::Ready {
                version: release.version.clone(),
                message,
            },
            None => Shown::Nothing(message),
        }
    }
}

/// Asks GitHub for the newest version. Gives back `None` if that's this one.
fn find() -> Result<Option<Release>> {
    let answer = account::ask_openly(NEWEST)
        .map_err(|_| problem("I couldn't look for updates. Are you online?"))?;
    read_release(&answer, VERSION)
}

/// Reads GitHub's answer. `current` is the version we have.
fn read_release(answer: &JsonObject, current: &str) -> Result<Option<Release>> {
    let unclear = || problem("I couldn't read what GitHub says about updates.");
    let tag = answer.GetNamedString(h!("tag_name")).unwrap_or_default();
    let version = tag.to_string_lossy();
    let version = version.trim_start_matches('v');
    let newest = numbers(version).ok_or_else(unclear)?;
    if Some(newest) <= numbers(current) {
        return Ok(None);
    }
    for file in answer.GetNamedArray(h!("assets"))? {
        let file = file.GetObject()?;
        let text = |name| -> String {
            let text = file.GetNamedString(name).unwrap_or_default();
            text.to_string_lossy()
        };
        let address = text(h!("browser_download_url"));
        if !address.ends_with(".msi") {
            continue;
        }
        let fingerprint = text(h!("digest"));
        let fingerprint = fingerprint.strip_prefix("sha256:").ok_or_else(unclear)?;
        if !address.starts_with(DOWNLOADS) {
            return Err(unclear());
        }
        return Ok(Some(Release {
            version: version.to_string(),
            address,
            fingerprint: fingerprint.to_lowercase(),
        }));
    }
    Err(problem("The new version isn't ready yet. Try again later."))
}

/// Turns a version like "0.2.0" into its numbers, which are easy to compare.
fn numbers(version: &str) -> Option<[u32; 3]> {
    let parts: Option<Vec<u32>> = version.split('.').map(|part| part.parse().ok()).collect();
    parts?.try_into().ok()
}

/// Downloads the installer, and starts the helper.
fn prepare(release: &Release) -> Result<()> {
    let file = account::download(&release.address)
        .map_err(|_| problem("The download didn't work. Try again."))?;
    if fingerprint(&file)? != release.fingerprint {
        return Err(problem("The download was damaged. Try again."));
    }
    let folder = folder();
    let program = std::env::current_exe()?;
    fs::create_dir_all(&folder)?;
    fs::write(folder.join(INSTALLER), file)?;
    fs::copy(&program, folder.join(HELPER))?;
    Command::new(folder.join(HELPER))
        .arg(INSTALL)
        .arg(&program)
        .spawn()?;
    Ok(())
}

fn fingerprint(file: &[u8]) -> Result<String> {
    let file = CryptographicBuffer::CreateFromByteArray(file)?;
    let scrambled = HashAlgorithmProvider::OpenAlgorithm(h!("SHA256"))?.HashData(&file)?;
    let text = CryptographicBuffer::EncodeToHexString(&scrambled)?;
    Ok(text.to_string_lossy().to_lowercase())
}

/// What the helper does: runs the installer, deletes it, and opens Offbeat again,
/// whether it worked or not.
pub fn help() -> Result<()> {
    let program = std::env::args_os().nth(2).map(PathBuf::from);
    let program = program.ok_or_else(|| problem("There's nothing to open afterwards."))?;
    let installer = folder().join(INSTALLER);
    // Use Windows' own installer, and not something else with the same name.
    let windows = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
    let result = Command::new(Path::new(&windows).join("System32\\msiexec.exe"))
        .arg("/i")
        .arg(&installer)
        // Shows how far it is, without asking anything.
        .args(["/passive", "/norestart"])
        .status();
    let _ = fs::remove_file(installer);

    let is_done = result.is_ok_and(|status| status.code().is_some_and(|code| DONE.contains(&code)));
    let mut offbeat = Command::new(program);
    if !is_done {
        offbeat.arg(FAILED);
    }
    offbeat.spawn()?;
    Ok(())
}

fn folder() -> PathBuf {
    std::env::temp_dir().join(FOLDER)
}

/// Deletes the installer and the helper, if they're there.
fn clean_up() {
    delete_files(&folder(), CLEAN_TRIES);
}

fn delete_files(folder: &Path, tries: u32) {
    for _ in 0..tries {
        for name in [INSTALLER, HELPER] {
            let _ = fs::remove_file(folder.join(name));
        }
        // This only works once it's empty.
        let _ = fs::remove_dir(folder);
        if !folder.exists() {
            return;
        }
        thread::sleep(Duration::from_secs(1));
    }
}

/// Whether a program is in this folder. Windows treats big and small letters as the
/// same.
fn is_in(program: &Path, folder: &str) -> bool {
    let small = |text: &str| text.trim_end_matches('\\').to_lowercase();
    let home = program.parent().map(|home| home.to_string_lossy());
    !folder.is_empty() && home.is_some_and(|home| small(&home) == small(folder))
}

fn problem(message: &str) -> Error {
    Error::new(E_FAIL, message)
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::core::HSTRING;

    fn answer(tag: &str, address: &str, digest: &str) -> JsonObject {
        let text = format!(
            r#"{{"tag_name":"{tag}","assets":[
                {{"browser_download_url":"{DOWNLOADS}{tag}/notes.txt","digest":null}},
                {{"browser_download_url":"{address}","digest":"{digest}"}}]}}"#
        );
        JsonObject::Parse(&HSTRING::from(text)).unwrap()
    }

    #[test]
    fn only_offers_newer_versions() {
        let address = format!("{DOWNLOADS}v0.10.0/offbeat-0.10.0.msi");
        let answer = answer("v0.10.0", &address, "sha256:ABC");
        let release = read_release(&answer, "0.9.3").unwrap().unwrap();
        assert_eq!(release.version, "0.10.0");
        assert_eq!(
            (release.address, release.fingerprint),
            (address, "abc".into())
        );
        for current in ["0.10.0", "0.10.1", "1.0.0"] {
            assert_eq!(read_release(&answer, current).unwrap(), None);
        }
    }

    #[test]
    fn refuses_anything_odd() {
        let good = format!("{DOWNLOADS}v9.0.0/offbeat-9.0.0.msi");
        let check =
            |tag, address: &str, digest| read_release(&answer(tag, address, digest), "0.2.0");
        assert!(check("v9.0.0", &good, "sha256:abc").is_ok());
        assert!(check("v9.0.0", "https://example.com/offbeat.msi", "sha256:abc").is_err());
        assert!(check("v9.0.0", &good, "").is_err()); // no fingerprint
        assert!(check("v9.0.0", &format!("{DOWNLOADS}offbeat.zip"), "sha256:abc").is_err());
        assert!(check("newest", &good, "sha256:abc").is_err());
        assert!(read_release(&JsonObject::new().unwrap(), "0.2.0").is_err());
    }

    #[test]
    fn knows_its_own_version() {
        assert!(numbers(VERSION).is_some());
        assert_eq!(numbers("1.2"), None);
    }

    #[test]
    fn fingerprints_like_everyone_else() {
        let empty = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
        assert_eq!(fingerprint(b"").unwrap(), empty);
    }

    #[test]
    fn deletes_only_its_own_files() {
        let folder = std::env::temp_dir().join(format!("offbeat-update-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        for name in [INSTALLER, HELPER, "holiday.txt"] {
            fs::write(folder.join(name), "x").unwrap();
        }
        delete_files(&folder, 1);
        assert!(!folder.join(INSTALLER).exists() && !folder.join(HELPER).exists());
        assert!(folder.join("holiday.txt").exists());
        fs::remove_file(folder.join("holiday.txt")).unwrap();
        delete_files(&folder, 1);
        assert!(!folder.exists());
    }

    #[test]
    fn knows_whether_it_was_installed() {
        let program = Path::new("C:\\Apps\\Offbeat\\offbeat.exe");
        assert!(is_in(program, "c:\\apps\\offbeat\\") && is_in(program, "C:\\Apps\\Offbeat"));
        assert!(!is_in(program, "C:\\Apps") && !is_in(program, ""));
    }

    #[test]
    fn hears_what_you_asked_for() {
        let mut update = Update::default();
        let failed = |by_hand| News::Checked {
            by_hand,
            found: Err(problem("Oh no")),
        };
        update.hear(failed(false));
        assert_eq!(update.shown(), Shown::Nothing(String::new()));
        update.is_checking = true;
        assert_eq!(update.shown(), Shown::Checking);
        update.hear(failed(true));
        assert_eq!(update.shown(), Shown::Nothing("Oh no".into()));
        update.is_installing = true;
        assert!(!update.hear(News::Installing(Err(problem("Oh no")))));
        assert!(update.hear(News::Installing(Ok(()))));
    }
}
