// The steps for connecting to Spotify, and the settings, shown where the
// playlists go.
//
// This file decides what each page says and what its buttons do. setup_paint.rs
// draws them. It remembers where you are even while the panel is closed.

use std::cell::RefCell;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::thread;

use windows::Win32::Foundation::{E_FAIL, HWND};
use windows::core::{Error, Result};

use crate::account::{self, ADDRESS, Playlist};
use crate::app::{self, report};
use crate::clipboard;
use crate::folders;
use crate::playlists;
use crate::settings;
use crate::source;
use crate::startup;
use crate::update::{self, Shown};
use crate::volume;
use crate::window::{ACCOUNT_NEWS, notifier};

/// Where you make your own Spotify app.
const DASHBOARD: &str = "https://developer.spotify.com/dashboard";
const PRIVACY_POLICY: &str = "https://github.com/hamhaw/offbeat/blob/main/PRIVACY.md";

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Page {
    Start,
    /// Sends you to Spotify's site.
    Dashboard,
    Form,
    /// Explains the address that you paste into Spotify's site.
    Address,
    AddId,
    /// The same, for the ID of a friend who has added you to their app.
    FriendId,
    SignIn,
    /// Helps when Spotify doesn't accept the address.
    WrongAddress,
    /// Waiting for you to finish in the browser.
    Waiting,
    Connected,
}

/// The pages that the settings button opens, on top of whatever was there.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Settings {
    Main,
    /// Asks whether you're sure, and what to do with your folders.
    Disconnect,
}

/// The boxes in Spotify's form. We have something to paste in each one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Field {
    Name,
    Description,
    Address,
}

/// What a button here does.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Press {
    GoTo(Page),
    OpenSpotify,
    OpenPolicy,
    Copy(Field),
    PasteId,
    SignIn,
    LoadPlaylists,
    OpenSettings,
    CloseSettings,
    StartWithWindows,
    RememberPlaylists,
    SwitchTheme,
    CheckByItself,
    CheckNow,
    Update,
    /// Shows the page about the new version.
    WhatsNew,
    /// Asks first.
    AskToDisconnect,
    Disconnect {
        delete_folders: bool,
    },
    Quit,
}

/// The space between the ticks in the settings.
const TICK_SPACE: f32 = 6.0;

/// One piece of a page. They go underneath each other, in order.
pub enum Part {
    /// The top line, with something on each side.
    Heading(&'static str, &'static str),
    /// How many of the steps you've reached.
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
    /// A button that copies something, and whether it already has.
    Copy(&'static str, bool, Press),
    /// Something you can turn on or off, and whether it's on.
    Tick(&'static str, bool, Press),
    Link(&'static str, Press),
    /// The red button above the very bottom. A page that's full leaves it out.
    Quit(&'static str, Press),
    /// Buttons at the very bottom, on the left and right.
    Footer(Option<(&'static str, Press)>, Option<(&'static str, Press)>),
    Space(f32),
}

/// What comes back from the work that has to wait for something.
enum News {
    Copied(Field),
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
    // The settings, if you've opened them.
    settings: Option<Settings>,
    client_id: String,
    // What went wrong, or empty.
    message: String,
    // What you've copied on this page.
    copied: Vec<Field>,
    is_checking: bool,
    // Whether Spotify has just said that your ID is right.
    id_works: bool,
    // Whether you're using a friend's ID, and skipped making an app.
    has_friend: bool,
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

/// Draws the page again, for when something else that's on it has changed.
pub fn redraw() {
    SETUP.with_borrow_mut(|setup| setup.version += 1);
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
        setup.settings.is_none()
            && setup.page == Page::Connected
            && setup.playlists.is_some_and(|count| count > 0)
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
    if let Press::Disconnect { delete_folders } = press {
        if let Err(error) = disconnect(delete_folders) {
            SETUP.with_borrow_mut(|setup| {
                setup.version += 1;
                setup.message = error.message();
            });
        }
        return;
    }
    SETUP.with_borrow_mut(|setup| setup.press(press, bar));
}

/// Goes back one page in the settings. Says whether they were open.
pub fn go_back() -> bool {
    SETUP.with_borrow_mut(|setup| {
        let was_open = setup.settings.is_some();
        if was_open {
            setup.show_settings(match setup.settings {
                Some(Settings::Disconnect) => Some(Settings::Main),
                _ => None,
            });
        }
        was_open
    })
}

/// Closes the settings, whichever page they're on.
pub fn close_settings() {
    while go_back() {}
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

/// Forgets your sign-in, and goes back to the start. Your folders say which
/// playlists you have, so you choose whether they stay.
pub fn disconnect(delete_folders: bool) -> Result<()> {
    account::disconnect()?;
    if delete_folders {
        report(folders::delete());
    }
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
            settings: None,
            client_id: saved_id.unwrap_or_default(),
            message: String::new(),
            copied: Vec::new(),
            is_checking: false,
            id_works: false,
            has_friend: false,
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

    fn show_settings(&mut self, settings: Option<Settings>) {
        self.settings = settings;
        self.message.clear();
        self.version += 1;
    }

    fn go_to(&mut self, page: Page) {
        self.page = page;
        self.settings = None;
        self.message.clear();
        self.copied.clear();
        self.is_checking = false;
        self.id_works = false;
    }

    fn press(&mut self, press: Press, bar: HWND) {
        self.version += 1;
        match press {
            Press::GoTo(page) => {
                // Going back also gives up on whatever we were waiting for.
                self.stop.store(true, Ordering::Relaxed);
                self.news = None;
                self.go_to(page);
                if matches!(page, Page::AddId | Page::FriendId) {
                    self.has_friend = page == Page::FriendId;
                }
            }
            // Starting a browser can take a moment, so don't make the panel wait.
            Press::OpenSpotify => {
                thread::spawn(|| report(account::open_browser(DASHBOARD)));
            }
            Press::OpenPolicy => {
                thread::spawn(|| report(account::open_browser(PRIVACY_POLICY)));
            }
            Press::Copy(field) => {
                self.start(bar, move |_| {
                    clipboard::copy(field.text()).map(|()| News::Copied(field))
                });
            }
            Press::PasteId if self.is_checking => {}
            Press::PasteId => {
                self.go_to(self.page);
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
            Press::OpenSettings => self.show_settings(Some(Settings::Main)),
            Press::CloseSettings => self.show_settings(None),
            Press::AskToDisconnect => self.show_settings(Some(Settings::Disconnect)),
            Press::StartWithWindows => {
                let changed = if startup::is_on() {
                    startup::turn_off()
                } else {
                    startup::turn_on()
                };
                self.message = trouble(changed);
            }
            Press::RememberPlaylists => {
                let changed = settings::set_remember_playlists(!settings::remembers_playlists());
                self.message = trouble(changed);
            }
            Press::SwitchTheme => {
                let changed = app::switch_theme();
                self.message = trouble(changed);
            }
            Press::CheckByItself => {
                let starts = !settings::checks_for_updates();
                let changed = settings::set_check_for_updates(starts);
                self.message = trouble(changed);
                if starts {
                    update::check();
                }
            }
            Press::CheckNow => update::check(),
            Press::Update => update::install(),
            Press::WhatsNew => {
                thread::spawn(|| report(account::open_browser(update::NEWEST_PAGE)));
            }
            Press::Quit => report(app::quit()),
            // The function that calls this one deals with it.
            Press::Disconnect { .. } => {}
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
            News::Copied(field) => self.copied.push(field),
            News::IdWorks(id) => {
                self.client_id = id;
                self.go_to(Page::SignIn);
                self.id_works = true;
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

    /// What the settings look like, from top to bottom.
    fn settings_parts(&self, page: Settings) -> Vec<Part> {
        let title = |text: &str| Part::Title(text.to_string());
        let text = |text: &str| Part::Text(text.to_string());

        let mut parts = Vec::new();
        match page {
            Settings::Main => {
                let (starts, remembers) = (startup::is_on(), settings::remembers_playlists());
                parts.push(Part::Heading("Settings", ""));
                // A new version goes first, as that's probably what you're here for.
                let has_update = update::is_ready();
                if has_update {
                    parts.extend(update_parts());
                    parts.push(Part::Space(16.0));
                }
                parts.extend([
                    Part::Tick("Start with Windows", starts, Press::StartWithWindows),
                    Part::Space(TICK_SPACE),
                    // On one line, so that Quit still fits when there's an update.
                    Part::Tick("Remember playlists", remembers, Press::RememberPlaylists),
                    Part::Space(TICK_SPACE),
                    Part::Tick("Classic theme", settings::is_classic(), Press::SwitchTheme),
                    Part::Space(TICK_SPACE),
                    Part::Tick(
                        "Check for updates",
                        settings::checks_for_updates(),
                        Press::CheckByItself,
                    ),
                    Part::Space(16.0),
                ]);
                if self.page == Page::Connected {
                    parts.push(Part::Button("Disconnect Spotify", Press::AskToDisconnect));
                    parts.push(Part::Space(16.0));
                }
                if !has_update {
                    parts.extend(update_parts());
                }
            }
            Settings::Disconnect => {
                parts.extend([
                    Part::Heading("Settings", ""),
                    title("Disconnect Spotify?"),
                    text("This deletes your sign-in from this PC. You can connect again later."),
                    Part::Space(12.0),
                ]);
                let disconnect = |delete_folders| Press::Disconnect { delete_folders };
                if folders::are_saved() {
                    parts.extend([
                        text("Your folders can stay on this PC until then, or go too."),
                        Part::Space(12.0),
                        Part::MainButton("Keep my folders", disconnect(false)),
                        Part::Space(6.0),
                        Part::Button("Delete them too", disconnect(true)),
                    ]);
                } else {
                    parts.push(Part::MainButton("Disconnect", disconnect(false)));
                }
            }
        }
        if !self.message.is_empty() {
            parts.push(Part::Space(12.0));
            parts.push(title(&self.message));
        }
        let back = match page {
            Settings::Main => Press::CloseSettings,
            Settings::Disconnect => Press::OpenSettings,
        };
        if page == Settings::Main {
            parts.push(Part::Quit("Quit Offbeat", Press::Quit));
        }
        let policy = (page == Settings::Main).then_some(("Privacy policy", Press::OpenPolicy));
        parts.push(Part::Footer(Some(("Back", back)), policy));
        parts
    }

    /// What the current page looks like, from top to bottom.
    fn parts(&self) -> Vec<Part> {
        if let Some(page) = self.settings {
            return self.settings_parts(page);
        }
        let title = |text: &str| Part::Title(text.to_string());
        let text = |text: &str| Part::Text(text.to_string());
        let back_to = |page| Some(("Back", Press::GoTo(page)));
        let copy =
            |label, field| Part::Copy(label, self.copied.contains(&field), Press::Copy(field));

        let mut parts = Vec::new();
        match self.page {
            Page::Start => parts.extend([
                Part::Heading("Playlists", ""),
                title("Want your playlists here?"),
                text("It's optional. It takes about 5 minutes, and needs Premium."),
                Part::Space(12.0),
                Part::MainButton("Set up", Press::GoTo(Page::Dashboard)),
                Part::Space(10.0),
                Part::Link("A friend sent me an ID", Press::GoTo(Page::FriendId)),
                Part::Space(16.0),
                title("Stays on your PC"),
                text("Nothing is sent to us, and we never see your password. Not made by Spotify."),
                Part::Footer(Some(("Privacy", Press::OpenPolicy)), Some(open_settings())),
            ]),
            Page::Dashboard => parts.extend([
                Part::Heading("Set up", "1/4"),
                Part::Progress(1),
                title("Open Spotify's page"),
                text("It's made for developers, so it looks technical. You only fill in one short form."),
                Part::Space(12.0),
                Part::MainButton("Open the page", Press::OpenSpotify),
                Part::Space(12.0),
                text("On that page:"),
                Part::Step("1", "Log in"),
                Part::Step("2", "Click Create app"),
                Part::Footer(back_to(Page::Start), Some(("Next", Press::GoTo(Page::Form)))),
            ]),
            Page::Form => parts.extend([
                Part::Heading("Set up", "2/4"),
                Part::Progress(2),
                title("Fill in the form"),
                text("Click to copy, then paste it in the box with that name."),
                Part::Space(8.0),
                copy("App name", Field::Name),
                Part::Space(6.0),
                copy("Description", Field::Description),
                Part::Space(6.0),
                copy("Redirect URI", Field::Address),
                Part::Space(8.0),
                text("If it asks, tick Web API. Agree to the terms, then save."),
                Part::Space(6.0),
                Part::Link("What's a redirect URI?", Press::GoTo(Page::Address)),
                Part::Footer(
                    back_to(Page::Dashboard),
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
                Part::Footer(back_to(Page::Form), None),
            ]),
            Page::AddId | Page::FriendId => {
                let is_friend = self.page == Page::FriendId;
                if is_friend {
                    parts.extend([
                        Part::Heading("Friend's ID", ""),
                        title("Use a friend's ID"),
                        text("They add your Spotify email to their app, then send you its Client ID to copy."),
                    ]);
                } else {
                    parts.extend([
                        Part::Heading("Set up", "3/4"),
                        Part::Progress(3),
                        title("Copy your Client ID"),
                        text("Copy it from your new app's page, then click below."),
                    ]);
                }
                parts.extend([
                    Part::Space(12.0),
                    Part::Warning("Do not copy the client secret"),
                    Part::Space(12.0),
                ]);
                parts.push(Part::MainButton("Paste ID", Press::PasteId));
                parts.push(Part::Space(12.0));
                if self.is_checking {
                    parts.push(title("Checking your ID"));
                } else if self.message.is_empty() {
                    parts.push(title("Good to know"));
                    parts.push(text("It's a public ID, not a password. We only send it to Spotify."));
                } else {
                    parts.push(title(&self.message));
                }
                let back = if is_friend { Page::Start } else { Page::Form };
                parts.push(Part::Footer(back_to(back), None));
            }
            Page::SignIn => {
                if self.has_friend {
                    parts.push(Part::Heading("Friend's ID", ""));
                } else {
                    parts.extend([Part::Heading("Set up", "4/4"), Part::Progress(4)]);
                }
                parts.extend([
                    title(if self.id_works {
                        "ID works, now sign in"
                    } else {
                        "Sign in"
                    }),
                    text("Spotify will ask if this app can:"),
                    Part::Step("-", "See your playlists"),
                    Part::Step("-", "See your devices"),
                    Part::Step("-", "Control playback"),
                    Part::Space(12.0),
                    Part::MainButton("Sign in", Press::SignIn),
                    Part::Space(12.0),
                ]);
                if self.message.is_empty() {
                    parts.push(title("Good to know"));
                    parts.push(text("Your password stays on Spotify's page. Disconnect any time in the settings."));
                } else {
                    parts.push(title(&self.message));
                }
                let back = if self.has_friend {
                    Page::FriendId
                } else {
                    Page::AddId
                };
                parts.push(Part::Footer(back_to(back), None));
            }
            Page::Waiting => parts.extend([
                Part::Heading("Sign in", ""),
                title("Waiting for Spotify"),
                text("Click Agree on Spotify's page in your browser. This changes by itself."),
                Part::Space(16.0),
                title("Does it say invalid redirect URI?"),
                Part::Space(4.0),
                Part::Link("Fix that", Press::GoTo(Page::WrongAddress)),
                Part::Footer(back_to(Page::SignIn), None),
            ]),
            Page::WrongAddress if self.has_friend => parts.extend([
                Part::Heading("Fix it", ""),
                title("The address didn't match"),
                text("Ask your friend to add this under Redirect URIs in their Spotify app:"),
                Part::Space(8.0),
                copy("Address", Field::Address),
                Part::Space(8.0),
                Part::MainButton("Sign in again", Press::SignIn),
                Part::Footer(back_to(Page::SignIn), None),
            ]),
            Page::WrongAddress => parts.extend([
                Part::Heading("Fix it", ""),
                title("The address didn't match"),
                Part::Step("1", "Open your app on Spotify's page"),
                Part::Step("2", "Click Edit next to App details"),
                Part::Step("3", "Paste the address under Redirect URIs"),
                Part::Step("4", "Save"),
                Part::Space(12.0),
                copy("Address", Field::Address),
                Part::Space(6.0),
                Part::Button("Open the page", Press::OpenSpotify),
                Part::Space(6.0),
                Part::MainButton("Sign in again", Press::SignIn),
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
                // The list has a button for this, but it isn't here yet.
                parts.push(Part::Footer(None, Some(open_settings())));
            }
        }
        parts
    }
}

/// The button that opens the settings, on pages without the list.
fn open_settings() -> (&'static str, Press) {
    let label = if update::is_ready() {
        "Update"
    } else {
        "Settings"
    };
    (label, Press::OpenSettings)
}

/// What the settings say about updates.
fn update_parts() -> Vec<Part> {
    let title = |text: String| Part::Title(text);
    let text = |text: &str| Part::Text(text.to_string());
    let current = format!("Version {}", update::VERSION);
    match update::shown() {
        Shown::Nothing(message) => {
            let mut parts = vec![title(current)];
            if !message.is_empty() {
                parts.push(text(&message));
            }
            parts.push(Part::Space(4.0));
            parts.push(Part::Link("Check now", Press::CheckNow));
            parts
        }
        Shown::Checking => vec![title(current), text("Checking for updates")],
        Shown::Ready { version, message } => {
            let button = if update::can_install() {
                Part::MainButton("Update", Press::Update)
            } else {
                Part::MainButton("Get it", Press::WhatsNew)
            };
            let mut parts = vec![title(format!("Version {version} is out"))];
            if message.is_empty() {
                parts.push(text(&format!("You have {}.", update::VERSION)));
            } else {
                parts.push(text(&message));
            }
            parts.extend([
                Part::Space(8.0),
                button,
                Part::Space(8.0),
                Part::Link("What's new", Press::WhatsNew),
            ]);
            parts
        }
        Shown::Installing => vec![
            title("Downloading".into()),
            text("Offbeat closes for a moment, then opens again."),
        ],
    }
}

impl Field {
    /// What to paste in this box.
    fn text(self) -> &'static str {
        match self {
            Field::Name => "My Offbeat",
            Field::Description => "A small remote for my taskbar",
            Field::Address => ADDRESS,
        }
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

/// What went wrong, in words, or nothing if it worked.
fn trouble(changed: Result<()>) -> String {
    changed.err().map_or(String::new(), |error| error.message())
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
    fn every_page_has_a_way_out() {
        let mut setup = Setup::new(None);
        for page in [
            Page::Start,
            Page::Dashboard,
            Page::Form,
            Page::Address,
            Page::AddId,
            Page::FriendId,
            Page::SignIn,
            Page::WrongAddress,
            Page::Waiting,
        ] {
            setup.page = page;
            let leaves = |button: &Option<(&str, Press)>| matches!(button, Some((_, Press::GoTo(to))) if *to != page);
            let has_way_out = setup.parts().iter().any(|part| match part {
                Part::MainButton(_, press) => matches!(press, Press::GoTo(_)),
                Part::Footer(left, right) => leaves(left) || leaves(right),
                _ => false,
            });
            assert!(has_way_out, "{page:?}");
        }
    }

    #[test]
    fn starts_where_it_should() {
        assert_eq!(Setup::new(None).page, Page::Start);
        assert_eq!(Setup::new(Some("id".into())).page, Page::Connected);
    }

    #[test]
    fn settings_go_back_one_page_at_a_time() {
        let open = |settings| {
            SETUP.with_borrow_mut(|setup| {
                *setup = Setup::new(Some("id".into()));
                setup.playlists = Some(3);
                setup.settings = settings;
            });
        };
        let now = || SETUP.with_borrow(|setup| setup.settings);
        open(Some(Settings::Disconnect));
        assert!(!shows_list() && is_connected());
        assert!(go_back());
        assert_eq!(now(), Some(Settings::Main));
        assert!(go_back());
        assert!(shows_list() && !go_back());

        open(Some(Settings::Disconnect));
        close_settings();
        assert!(shows_list());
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
