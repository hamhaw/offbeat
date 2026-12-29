// The steps for connecting to Spotify, shown where the playlists go.
//
// This file decides what each step says and what its buttons do. setup_paint.rs
// draws them. It remembers where you are even while the panel is closed.

use std::cell::RefCell;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::thread;

use windows::Win32::Foundation::{E_FAIL, HWND};
use windows::core::{Error, Result};

use crate::account::{self, ADDRESS, Playlist};
use crate::app::report;
use crate::clipboard;
use crate::playlists;
use crate::source;
use crate::volume;
use crate::window::{ACCOUNT_NEWS, notifier};

/// Where you make your own Spotify app.
const DASHBOARD: &str = "https://developer.spotify.com/dashboard";

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Page {
    Start,
    CreateApp,
    /// Explains the address that you paste into Spotify's site.
    Address,
    AddId,
    SignIn,
    /// Waiting for you to finish in the browser.
    Waiting,
    Connected,
}

/// What a button here does.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Press {
    GoTo(Page),
    OpenSpotify,
    CopyAddress,
    PasteId,
    SignIn,
    LoadPlaylists,
}

/// One piece of a page. They go underneath each other, in order.
pub enum Part {
    /// The top line, with something on each side.
    Heading(&'static str, &'static str),
    /// How many of the three steps you've reached.
    Progress(usize),
    Title(String),
    Text(String),
    /// A line with a number or dash in front.
    Step(&'static str, &'static str),
    /// The address, in a box.
    Address,
    /// Something you mustn't do, in a red box.
    Warning(&'static str),
    MainButton(&'static str, Press),
    Button(&'static str, Press),
    Link(&'static str, Press),
    /// Buttons at the very bottom, on the left and right.
    Footer(Option<(&'static str, Press)>, Option<(&'static str, Press)>),
    Space(f32),
}

/// What comes back from the work that has to wait for something.
enum News {
    Copied,
    IdWorks(String),
    SignedIn,
    Playlists(Vec<Playlist>),
    /// `ended` means that you have to sign in again.
    Failed {
        ended: bool,
        message: String,
    },
}

struct Setup {
    page: Page,
    client_id: String,
    // What went wrong, or empty.
    message: String,
    copied: bool,
    is_checking: bool,
    // Whether Spotify has let us in since the app started. A sign-in that we
    // saved earlier may not work any more, so having one isn't enough.
    has_answered: bool,
    // How many playlists we found, once they've loaded.
    playlists: Option<usize>,
    // Tells the work we started last to give up.
    stop: Arc<AtomicBool>,
    news: Option<Receiver<News>>,
    // Goes up with every change, so the painter knows when to draw it again.
    version: u32,
}

thread_local! {
    static SETUP: RefCell<Setup> = RefCell::new(Setup::new(account::saved_id()));
}

/// Goes up each time a page changes.
pub fn version() -> u32 {
    SETUP.with_borrow(|setup| setup.version)
}

pub fn parts() -> Vec<Part> {
    SETUP.with_borrow(Setup::parts)
}

/// Whether you're in the middle of setting up. The panel stays open then, so that
/// you can read the steps while you're using your browser.
pub fn is_busy() -> bool {
    SETUP.with_borrow(|setup| !matches!(setup.page, Page::Start | Page::Connected))
}

/// Whether you've signed in to Spotify, now or earlier. Spotify may not have
/// answered us yet.
pub fn is_connected() -> bool {
    SETUP.with_borrow(|setup| setup.page == Page::Connected)
}

/// Whether we're really connected: you've signed in, and Spotify has answered.
pub fn has_answered() -> bool {
    SETUP.with_borrow(Setup::is_online)
}

/// Notes that Spotify has answered something else we asked, like the volume.
pub fn note_answer() {
    SETUP.with_borrow_mut(|setup| {
        if !setup.has_answered {
            setup.has_answered = true;
            setup.version += 1;
        }
    });
}

/// Whether your playlists are here, so they show instead of a page.
pub fn shows_list() -> bool {
    SETUP.with_borrow(|setup| {
        setup.page == Page::Connected && setup.playlists.is_some_and(|count| count > 0)
    })
}

/// Goes back to the Sign in button, for when Spotify wants you to sign in again.
pub fn sign_in_again(message: String) {
    SETUP.with_borrow_mut(|setup| {
        setup.version += 1;
        setup.go_to(Page::SignIn);
        setup.has_answered = false;
        setup.playlists = None;
        setup.message = message;
    });
}

/// Does what a button is for. `bar` hears about it when there's news.
pub fn press(press: Press, bar: HWND) {
    SETUP.with_borrow_mut(|setup| setup.press(press, bar));
}

/// Loads your playlists the first time you slide them out.
pub fn opened(bar: HWND) {
    SETUP.with_borrow_mut(|setup| {
        if setup.page == Page::Connected && setup.playlists.is_none() && setup.news.is_none() {
            setup.press(Press::LoadPlaylists, bar);
        }
    });
}

/// Deals with whatever the work has found out. The bar calls this.
pub fn receive(bar: HWND) {
    SETUP.with_borrow_mut(|setup| {
        let news = setup.news.as_ref().and_then(|news| news.try_recv().ok());
        if let Some(news) = news {
            setup.news = None;
            setup.hear(news, bar);
        }
    });
}

/// Forgets your sign-in, and goes back to the start.
pub fn disconnect() -> Result<()> {
    account::disconnect()?;
    playlists::clear();
    volume::clear();
    source::clear();
    SETUP.with_borrow_mut(|setup| {
        setup.stop.store(true, Ordering::Relaxed);
        let version = setup.version + 1;
        *setup = Setup::new(None);
        setup.version = version;
    });
    Ok(())
}

impl Setup {
    fn new(saved_id: Option<String>) -> Setup {
        Setup {
            page: if saved_id.is_some() {
                Page::Connected
            } else {
                Page::Start
            },
            client_id: saved_id.unwrap_or_default(),
            message: String::new(),
            copied: false,
            is_checking: false,
            has_answered: false,
            playlists: None,
            stop: Arc::default(),
            news: None,
            version: 0,
        }
    }

    fn is_online(&self) -> bool {
        self.page == Page::Connected && self.has_answered
    }

    fn go_to(&mut self, page: Page) {
        self.page = page;
        self.message.clear();
        self.copied = false;
        self.is_checking = false;
    }

    fn press(&mut self, press: Press, bar: HWND) {
        self.version += 1;
        match press {
            Press::GoTo(page) => {
                // Going back also gives up on whatever we were waiting for.
                self.stop.store(true, Ordering::Relaxed);
                self.news = None;
                self.go_to(page);
            }
            // Starting a browser can take a moment, so don't make the panel wait.
            Press::OpenSpotify => {
                thread::spawn(|| report(account::open_browser(DASHBOARD)));
            }
            Press::CopyAddress => {
                self.start(bar, |_| clipboard::copy(ADDRESS).map(|()| News::Copied));
            }
            Press::PasteId if self.is_checking => {}
            Press::PasteId => {
                self.go_to(Page::AddId);
                self.is_checking = true;
                self.start(bar, |_| {
                    let id = read_id(&clipboard::paste()?)?;
                    account::check_id(&id)?;
                    Ok(News::IdWorks(id))
                });
            }
            Press::SignIn => {
                self.go_to(Page::Waiting);
                let id = self.client_id.clone();
                self.start(bar, move |stop| {
                    account::connect(&id, stop).map(|()| News::SignedIn)
                });
            }
            Press::LoadPlaylists => {
                self.go_to(Page::Connected);
                self.start(bar, |_| account::get_playlists().map(News::Playlists));
            }
        }
    }

    /// Does some work on a thread of its own, then lets the bar know.
    fn start(
        &mut self,
        bar: HWND,
        work: impl FnOnce(&AtomicBool) -> Result<News> + Send + 'static,
    ) {
        // Whatever we asked for before doesn't matter any more.
        self.stop.store(true, Ordering::Relaxed);
        let stop = Arc::new(AtomicBool::new(false));
        self.stop = stop.clone();

        let (outbox, news) = mpsc::channel();
        self.news = Some(news);
        let notify = notifier(bar, ACCOUNT_NEWS);
        thread::spawn(move || {
            let news = work(&stop).unwrap_or_else(|error| News::Failed {
                ended: error.code() == account::ENDED,
                message: error.message(),
            });
            let _ = outbox.send(news);
            notify();
        });
    }

    fn hear(&mut self, news: News, bar: HWND) {
        self.version += 1;
        match news {
            News::Copied => self.copied = true,
            News::IdWorks(id) => {
                self.client_id = id;
                self.go_to(Page::SignIn);
            }
            News::SignedIn => {
                self.has_answered = true;
                self.press(Press::LoadPlaylists, bar);
            }
            News::Playlists(list) => {
                self.has_answered = true;
                self.playlists = Some(list.len());
                playlists::fill(list, bar);
            }
            News::Failed { ended, message } => {
                // Both of these mean that you need the Sign in button again.
                if ended || self.page == Page::Waiting {
                    self.has_answered = false;
                    self.go_to(Page::SignIn);
                }
                self.is_checking = false;
                self.message = message;
            }
        }
    }

    /// What the current page looks like, from top to bottom.
    fn parts(&self) -> Vec<Part> {
        let title = |text: &str| Part::Title(text.to_string());
        let text = |text: &str| Part::Text(text.to_string());
        let back_to = |page| Some(("Back", Press::GoTo(page)));

        let mut parts = Vec::new();
        match self.page {
            Page::Start => parts.extend([
                Part::Heading("Playlists", ""),
                title("Not set up yet"),
                text("Connect your own Spotify to pick playlists here. It takes a few minutes, once."),
                Part::Space(16.0),
                Part::MainButton("Set up", Press::GoTo(Page::CreateApp)),
                Part::Space(16.0),
                title("Good to know"),
                text("Not made by Spotify. This app only talks to Spotify, and never sees your password."),
            ]),
            Page::CreateApp => parts.extend([
                Part::Heading("Set up", "1/3"),
                Part::Progress(1),
                title("Create an app"),
                Part::Step("1", "Log in, then click Create app"),
                Part::Step("2", "Pick any name"),
                Part::Step("3", "Paste our address as Redirect URI"),
                Part::Step("4", "Tick Web API"),
                Part::Step("5", "Save"),
                Part::Space(12.0),
                Part::MainButton("Spotify dev dashboard", Press::OpenSpotify),
                Part::Space(8.0),
                Part::Button(
                    if self.copied { "Copied" } else { "Copy address" },
                    Press::CopyAddress,
                ),
                Part::Space(8.0),
                Part::Link("What's this address?", Press::GoTo(Page::Address)),
                Part::Footer(
                    back_to(Page::Start),
                    Some(("Next", Press::GoTo(Page::AddId))),
                ),
            ]),
            Page::Address => parts.extend([
                Part::Heading("The address", ""),
                Part::Address,
                Part::Space(8.0),
                title("It's your own PC"),
                text("127.0.0.1 always means \"this computer\". It isn't a website."),
                Part::Space(9.0),
                text("After you sign in, Spotify sends your browser here so the app knows."),
                Part::Space(9.0),
                text("It's only open while you sign in, and other PCs can't reach it."),
                Part::Footer(back_to(Page::CreateApp), None),
            ]),
            Page::AddId => {
                parts.extend([
                    Part::Heading("Set up", "2/3"),
                    Part::Progress(2),
                    title("Add your ID"),
                    text("Copy the Client ID from your app's page, then click below."),
                    Part::Space(12.0),
                    Part::Warning("Do not copy the client secret"),
                    Part::Space(12.0),
                    Part::MainButton(
                        if self.is_checking { "Checking" } else { "Paste ID" },
                        Press::PasteId,
                    ),
                    Part::Space(16.0),
                ]);
                if self.message.is_empty() {
                    parts.push(title("Good to know"));
                    parts.push(text("The ID isn't a password. We only send it to Spotify."));
                } else {
                    parts.push(title(&self.message));
                }
                parts.push(Part::Footer(back_to(Page::CreateApp), None));
            }
            Page::SignIn => {
                parts.extend([
                    Part::Heading("Set up", "3/3"),
                    Part::Progress(3),
                    title("Sign in"),
                    text("Spotify will ask if this app can:"),
                    Part::Step("-", "See your playlists"),
                    Part::Step("-", "See your devices"),
                    Part::Step("-", "Control playback"),
                    Part::Space(16.0),
                    Part::MainButton("Sign in", Press::SignIn),
                    Part::Space(16.0),
                ]);
                if self.message.is_empty() {
                    parts.push(title("Good to know"));
                    parts.push(text("Your password stays on Spotify's page. Disconnect any time from the tray icon."));
                } else {
                    parts.push(title(&self.message));
                }
                parts.push(Part::Footer(back_to(Page::AddId), None));
            }
            Page::Waiting => parts.extend([
                Part::Heading("Set up", "3/3"),
                Part::Progress(3),
                title("Waiting for Spotify"),
                text("Finish signing in on Spotify's page in your browser. This changes by itself."),
                Part::Footer(back_to(Page::SignIn), None),
            ]),
            Page::Connected => {
                let state = match (self.has_answered, self.message.is_empty()) {
                    (true, _) => "Connected",
                    (false, true) => "Connecting",
                    (false, false) => "Not connected",
                };
                parts.extend([Part::Heading("Playlists", ""), title(state)]);
                if !self.message.is_empty() {
                    parts.push(text(&self.message));
                    parts.push(Part::Space(16.0));
                    parts.push(Part::MainButton("Try again", Press::LoadPlaylists));
                } else if self.playlists == Some(0) {
                    parts.push(text("You don't have any playlists yet."));
                } else {
                    parts.push(text("Loading your playlists"));
                }
            }
        }
        parts
    }
}

/// Checks that what you copied looks like a Client ID, before asking Spotify.
fn read_id(copied: &str) -> Result<String> {
    let id = copied.trim();
    if id.len() == 32 && id.chars().all(|letter| letter.is_ascii_hexdigit()) {
        return Ok(id.to_string());
    }
    Err(Error::new(
        E_FAIL,
        "That isn't a Client ID. It has 32 letters and numbers.",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_accepts_things_that_look_like_an_id() {
        let id = "0123456789abcdef0123456789abcdef";
        assert_eq!(read_id(&format!("  {id}\r\n")).unwrap(), id);
        assert!(read_id("").is_err());
        assert!(read_id(ADDRESS).is_err());
        assert!(read_id(&"z".repeat(32)).is_err());
    }

    #[test]
    fn starts_where_it_should() {
        assert_eq!(Setup::new(None).page, Page::Start);
        assert_eq!(Setup::new(Some("id".into())).page, Page::Connected);
    }

    #[test]
    fn a_saved_sign_in_is_not_a_connection_yet() {
        let mut setup = Setup::new(Some("id".into()));
        assert!(!setup.is_online());
        let message = "No internet".into();
        let ended = false;
        setup.hear(News::Failed { ended, message }, HWND::default());
        assert!(!setup.is_online());
        setup.hear(News::Playlists(Vec::new()), HWND::default());
        assert!(setup.is_online());
        let message = "Sign in again".into();
        let ended = true;
        setup.hear(News::Failed { ended, message }, HWND::default());
        assert!(!setup.is_online());
    }

    #[test]
    fn goes_back_to_signing_in_when_it_ends() {
        let mut setup = Setup::new(Some("id".into()));
        let failed = |ended| News::Failed {
            ended,
            message: "Oh no".into(),
        };
        setup.hear(failed(false), HWND::default());
        assert_eq!(setup.page, Page::Connected);
        setup.hear(failed(true), HWND::default());
        assert_eq!(setup.page, Page::SignIn);
        assert_eq!(setup.message, "Oh no");
    }
}
