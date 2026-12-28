// Does everything that involves waiting for Spotify, away from the bar.
//
// A program can do several things at once by using threads. The bar's thread
// must always be ready for the mouse, so it should never sit waiting. This
// starts a second thread that does the waiting instead.
//
// They only talk through two letterboxes (channels):
//   jobs   the bar asks for something, such as "skip to the next song"
//   news   this thread sends back what it finds, whenever something changes

use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread;
use std::time::Duration;

use windows::core::Result;

use crate::app::report;
use crate::media::{
    Action, NowPlaying, Progress, Session, find_spotify, get_now_playing, get_progress,
    on_apps_change, on_progress_change, on_song_change, send,
};

/// How long to wait before trying again, and how many times to try.
const RETRY_AFTER: Duration = Duration::from_millis(500);
const RETRIES: u32 = 3;

enum Job {
    /// Look at what's playing.
    Look,
    /// Look only at how far through the song we are, which is much quicker.
    LookAtProgress,
    /// Ask Spotify to do something.
    Do(Action),
    Stop,
}

pub enum News {
    /// The current song, or `None` if Spotify is closed or hasn't played yet.
    Song(Option<NowPlaying>),
    Progress(Option<Progress>),
}

/// The bar's end of the two letterboxes.
pub struct Worker {
    jobs: Sender<Job>,
    news: Receiver<News>,
}

impl Worker {
    /// Starts the second thread. It runs `notify` each time there's news.
    pub fn start(notify: impl Fn() + Send + 'static) -> Worker {
        let (jobs, inbox) = mpsc::channel();
        let (outbox, news) = mpsc::channel();
        let own_jobs = jobs.clone();
        thread::spawn(move || report(work(own_jobs, inbox, outbox, notify)));
        Worker { jobs, news }
    }

    /// Asks Spotify to do something, without waiting for it.
    pub fn ask(&self, action: Action) {
        let _ = self.jobs.send(Job::Do(action));
    }

    /// Everything that has arrived since last time.
    pub fn news(&self) -> Vec<News> {
        self.news.try_iter().collect()
    }
}

/// Runs by itself when the bar closes, to end the second thread too.
impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.jobs.send(Job::Stop);
    }
}

/// What the second thread does, until it's told to stop.
fn work(
    jobs: Sender<Job>,
    inbox: Receiver<Job>,
    outbox: Sender<News>,
    notify: impl Fn(),
) -> Result<()> {
    // When something changes in Spotify, give ourselves the job of looking.
    let progress_jobs = jobs.clone();
    let look = move || {
        let _ = jobs.send(Job::Look);
    };
    let look_at_progress = move || {
        let _ = progress_jobs.send(Job::LookAtProgress);
    };
    let tell_progress = |session: &Option<Session>| {
        let progress = session.as_ref().and_then(|s| get_progress(s).ok()?);
        let _ = outbox.send(News::Progress(progress));
        notify();
    };
    // Never used again, but Windows stops telling us about apps if we let go.
    let _apps = on_apps_change(look.clone())?;
    look();

    let mut session = None;
    let mut last_song = None;
    let mut retries = RETRIES;
    let mut is_complete = true;

    loop {
        // Sleep here, using no CPU, until there's a job. If the last look went
        // wrong, only sleep for a moment, then look again.
        let job = if is_complete || retries == 0 {
            inbox.recv().unwrap_or(Job::Stop)
        } else {
            match inbox.recv_timeout(RETRY_AFTER) {
                Ok(job) => job,
                Err(RecvTimeoutError::Timeout) => {
                    retries -= 1;
                    Job::Look
                }
                Err(RecvTimeoutError::Disconnected) => Job::Stop,
            }
        };

        match job {
            Job::Stop => return Ok(()),
            Job::Do(action) => report(send(action)),
            Job::LookAtProgress => tell_progress(&session),
            Job::Look => {
                // Start listening to Spotify if it has just opened.
                let found = find_spotify();
                if let Ok(found) = found
                    && found.is_some() != session.is_some()
                {
                    if let Some(new_session) = &found {
                        report(on_song_change(new_session, look.clone()));
                        report(on_progress_change(new_session, look_at_progress.clone()));
                    }
                    session = found;
                }

                match get_now_playing() {
                    Ok(song) => {
                        // The cover can arrive a little later than the title.
                        is_complete = song.as_ref().is_none_or(|song| !song.cover.is_empty());
                        if last_song.as_ref() != Some(&song) {
                            retries = RETRIES;
                            last_song = Some(song.clone());
                            let _ = outbox.send(News::Song(song));
                            notify();
                        }
                    }
                    Err(error) => {
                        is_complete = false;
                        report(Err(error));
                    }
                }
                if is_complete {
                    retries = RETRIES;
                }
                tell_progress(&session);
            }
        }
    }
}
