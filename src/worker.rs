// Does everything that involves waiting for Spotify, away from the bar.
//
// A program can do several things at once by using threads. The bar's thread
// must always be ready for the mouse, so it should never sit waiting. This
// starts a second thread that does the waiting instead.
//
// They only talk through two letterboxes (channels):
//   jobs   the bar asks for something, such as "skip to the next song"
//   news   this thread sends back the song, whenever it changes

use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread;
use std::time::Duration;

use windows::core::Result;

use crate::app::report;
use crate::media::{
    Action, NowPlaying, find_spotify, get_now_playing, on_apps_change, on_song_change, send,
};

/// How long to wait before trying again, and how many times to try.
const RETRY_AFTER: Duration = Duration::from_millis(500);
const RETRIES: u32 = 3;

enum Job {
    /// Look at what's playing.
    Look,
    /// Ask Spotify to do something.
    Do(Action),
    Stop,
}

/// The bar's end of the two letterboxes.
pub struct Worker {
    jobs: Sender<Job>,
    news: Receiver<Option<NowPlaying>>,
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

    /// The latest song, if there's been news since last time. The song itself is
    /// `None` when Spotify is closed, which is why there are two `Option`s.
    pub fn latest(&self) -> Option<Option<NowPlaying>> {
        self.news.try_iter().last()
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
    outbox: Sender<Option<NowPlaying>>,
    notify: impl Fn(),
) -> Result<()> {
    // When something changes in Spotify, give ourselves the job of looking.
    let look = move || {
        let _ = jobs.send(Job::Look);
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
            Job::Look => {
                // Start listening to Spotify if it has just opened.
                let found = find_spotify();
                if let Ok(found) = found
                    && found.is_some() != session.is_some()
                {
                    if let Some(new_session) = &found {
                        report(on_song_change(new_session, look.clone()));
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
                            let _ = outbox.send(song);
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
            }
        }
    }
}
