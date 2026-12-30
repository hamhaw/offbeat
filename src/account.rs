// Signs in to your Spotify account, and gets your playlists from it.
//
// Signing in happens on Spotify's own page, so we never see your password:
//   1. We open the page in your browser, with a scrambled copy of a secret.
//   2. You agree, and Spotify sends the browser back to us with a code.
//   3. We swap the code and the real secret for a long-lived key. A code that
//      somebody else got hold of would be useless without the secret.
//
// Windows Credential Manager keeps the key, so it's never in this folder.

use std::io::{BufRead, BufReader, ErrorKind, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use windows::Data::Json::{JsonObject, JsonValue, JsonValueType};
use windows::Foundation::{Uri, WwwFormUrlDecoder};
use windows::Security::Cryptography::Core::HashAlgorithmProvider;
use windows::Security::Cryptography::{BinaryStringEncoding, CryptographicBuffer};
use windows::Storage::Streams::{IBuffer, UnicodeEncoding};
use windows::Web::Http::Filters::HttpBaseProtocolFilter;
use windows::Web::Http::{
    HttpClient, HttpMethod, HttpRequestMessage, HttpStatusCode, HttpStringContent,
};
use windows::Win32::Foundation::{E_ACCESSDENIED, E_FAIL, ERROR_NOT_FOUND};
use windows::Win32::Security::Credentials::{
    CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC, CREDENTIALW, CredDeleteW, CredFree, CredReadW,
    CredWriteW,
};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{Array, Error, HRESULT, HSTRING, PCWSTR, PWSTR, Result, h, w};

use crate::spotify_app;

const SIGN_IN_PAGE: &str = "https://accounts.spotify.com/authorize";
const KEY_PAGE: &str = "https://accounts.spotify.com/api/token";
/// Everything that needs a key is under here.
const API: &str = "https://api.spotify.com/";
const PLAYLISTS_PAGE: &str = "https://api.spotify.com/v1/me/playlists?limit=50";

const PLAY_PAGE: &str = "https://api.spotify.com/v1/me/player/play";

const DEVICES_PAGE: &str = "https://api.spotify.com/v1/me/player/devices";

const VOLUME_PAGE: &str = "https://api.spotify.com/v1/me/player/volume";

const PLAYER_PAGE: &str = "https://api.spotify.com/v1/me/player?additional_types=episode";

/// We don't show more letters than this of why Spotify refused.
const LONGEST_REASON: usize = 80;

/// What we ask to be allowed to do: see your playlists, find Spotify on this PC,
/// and play something or change the volume there.
const PERMISSIONS: &str =
    "playlist-read-private user-read-playback-state user-modify-playback-state";

/// Where Spotify sends your browser after you sign in: back to this PC. It has to
/// be in your Spotify app's settings too.
pub const ADDRESS: &str = "http://127.0.0.1:47821/callback";
/// The number in that address. It's an unusual one, because popular ones like 8000
/// are often taken by other programs.
const PORT: u16 = 47821;

/// The kind of error that means you have to sign in again.
pub const ENDED: HRESULT = E_ACCESSDENIED;

/// How long you have to finish signing in.
const SIGN_IN_TIME: Duration = Duration::from_secs(300);
const CHECK_EVERY: Duration = Duration::from_millis(200);
/// How long a browser gets to say what it wants, and the most it can say.
const READ_TIME: Duration = Duration::from_secs(2);
const READ_LIMIT: u64 = 16_384;

/// Spotify's short-lived keys last an hour. We get a new one a bit before that.
const KEY_TIME: Duration = Duration::from_secs(50 * 60);
/// How long Spotify gets to open and start playing.
const OPEN_TIME: Duration = Duration::from_secs(25);
const TRY_AGAIN_AFTER: Duration = Duration::from_millis(1000);

/// The name of our entry in Credential Manager.
const ENTRY: PCWSTR = w!("offbeat");

/// What Credential Manager keeps for us.
struct Account {
    /// Says which Spotify developer app we are. This one isn't a secret.
    client_id: String,
    /// The long-lived key, which gets us a new short-lived one each time.
    key: String,
}

/// The short-lived key we're using, and when we got it. Several threads can need
/// it at once, so the Mutex makes them take turns.
static SHORT_KEY: Mutex<Option<(String, Instant)>> = Mutex::new(None);

/// Goes up each time you pick a playlist, so an older pick knows to give up.
static LATEST_PICK: AtomicU32 = AtomicU32::new(0);

pub struct Playlist {
    pub name: String,
    /// Spotify's own name for it, like "spotify:playlist:37i9dQ".
    pub uri: String,
    /// Where its cover is on the internet, or empty if it hasn't got one.
    pub cover: String,
}

/// What's playing, and where it comes from.
#[derive(Clone, Debug, PartialEq)]
pub struct Playing {
    pub title: String,
    // Spotify's own names for these. A podcast counts as both the artist and the
    // album of its episodes, and with several artists it's the first.
    pub song: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
    /// The playlist, if it's playing from one.
    pub playlist: Option<String>,
}

/// Spotify on this PC, as something with a volume.
pub struct Speaker {
    /// Spotify's number for it, which can change when Spotify restarts.
    pub id: String,
    /// From 0 to 100.
    pub volume: u32,
}

/// How changing the volume went.
#[derive(Debug, PartialEq)]
pub enum Change {
    Done,
    /// Spotify can't find that number any more.
    NotReady,
    /// You need Premium for this.
    NotAllowed,
}

/// Signs in to Spotify, which takes until you've finished in your browser. It
/// gives up if `stop` becomes true.
pub fn connect(client_id: &str, stop: &AtomicBool) -> Result<()> {
    // If something else is using ours, port 0 means "any free one". Spotify
    // allows that, as long as the rest of the address is the same.
    let listener =
        TcpListener::bind(("127.0.0.1", PORT)).or_else(|_| TcpListener::bind("127.0.0.1:0"))?;
    let port = listener.local_addr()?.port();
    let return_to = ADDRESS.replace(&PORT.to_string(), &port.to_string());
    let secret = random_text()?;
    // Spotify hands this back, which proves that the answer is for us.
    let state = random_text()?;

    let question = form(&[
        ("client_id", client_id),
        ("response_type", "code"),
        ("redirect_uri", &return_to),
        ("scope", PERMISSIONS),
        ("state", &state),
        ("code_challenge_method", "S256"),
        ("code_challenge", &scramble(&secret)?),
    ])?;
    open_browser(&format!("{SIGN_IN_PAGE}?{question}"))?;
    let code = wait_for_code(&listener, &state, stop)?;

    let answer = ask_for_key(&[
        ("grant_type", "authorization_code"),
        ("code", &code),
        ("redirect_uri", &return_to),
        ("client_id", client_id),
        ("code_verifier", &secret),
    ])?;
    let key = answer
        .GetNamedString(h!("refresh_token"))?
        .to_string_lossy();
    if stop.load(Ordering::Relaxed) {
        return Err(problem("Signing in was cancelled."));
    }
    let client_id = client_id.to_string();
    forget_short_key();
    save_account(&Account { client_id, key })
}

/// Asks Spotify whether it knows this Client ID, without signing in.
pub fn check_id(client_id: &str) -> Result<()> {
    // The code is made up. Spotify looks at the ID first, so what it complains
    // about tells us whether that part was right.
    let (_, answer) = post(&[
        ("grant_type", "authorization_code"),
        ("code", "none"),
        ("redirect_uri", ADDRESS),
        ("client_id", client_id),
        ("code_verifier", &random_text()?),
    ])?;
    let reason = answer.GetNamedString(h!("error")).unwrap_or_default();
    if reason == "invalid_grant" {
        Ok(())
    } else if reason == "invalid_client" {
        Err(problem(
            "Spotify doesn't know that ID. Copy the public Client ID, not the secret.",
        ))
    } else {
        Err(problem("Spotify couldn't check that ID. Try again."))
    }
}

/// The Client ID you signed in with, or `None` if you haven't.
pub fn saved_id() -> Option<String> {
    saved_account().ok().map(|account| account.client_id)
}

pub fn get_playlists() -> Result<Vec<Playlist>> {
    let mut playlists = Vec::new();
    // Spotify sends 50 at a time, along with where to find the next 50.
    let mut next = Some(PLAYLISTS_PAGE.to_string());
    while let Some(page) = next {
        let (status, answer) = ask(HttpMethod::Get()?, &page, None)?;
        check(status, &answer)?;
        next = read_page(&answer, &mut playlists)?;
    }
    Ok(playlists)
}

/// Adds one page of playlists to the others, and says where the next page is.
fn read_page(answer: &JsonObject, playlists: &mut Vec<Playlist>) -> Result<Option<String>> {
    for item in answer.GetNamedArray(h!("items"))? {
        // Spotify sometimes leaves gaps in the list.
        if item.ValueType()? != JsonValueType::Object {
            continue;
        }
        let item = item.GetObject()?;
        playlists.push(Playlist {
            name: item.GetNamedString(h!("name"))?.to_string_lossy(),
            uri: item.GetNamedString(h!("uri"))?.to_string_lossy(),
            cover: smallest_cover(&item).unwrap_or_default(),
        });
    }
    let next = answer.GetNamedValue(h!("next"))?;
    if next.ValueType()? != JsonValueType::String {
        return Ok(None);
    }
    // Our key goes along with the question, so only ever send it to Spotify.
    let next = next.GetString()?.to_string_lossy();
    Ok(next.starts_with(API).then_some(next))
}

/// Finds a playlist's cover. Spotify lists several sizes, with the smallest last.
fn smallest_cover(playlist: &JsonObject) -> Result<String> {
    let covers = playlist.GetNamedArray(h!("images"))?;
    let last = covers.Size()?.saturating_sub(1);
    let address = covers.GetObjectAt(last)?.GetNamedString(h!("url"))?;
    Ok(address.to_string_lossy())
}

/// Asks something that anyone may know, so without a key.
pub fn ask_openly(page: &str) -> Result<JsonObject> {
    let page = Uri::CreateUri(&HSTRING::from(page))?;
    let request = HttpRequestMessage::Create(&HttpMethod::Get()?, &page)?;
    // GitHub wants to know which app is asking.
    request.Headers()?.UserAgent()?.TryParseAdd(h!("Offbeat"))?;
    let (status, answer) = send(&request)?;
    check(status, &answer)?;
    Ok(answer)
}

/// Downloads a cover, or anything else that anyone can see, so this doesn't need a
/// key.
pub fn download(address: &str) -> Result<Vec<u8>> {
    if !address.starts_with("https://") {
        return Err(problem("That isn't a safe address."));
    }
    let address = Uri::CreateUri(&HSTRING::from(address))?;
    let file = client()?.GetBufferAsync(&address)?.join()?;
    let mut bytes = Array::new();
    CryptographicBuffer::CopyToByteArray(&file, &mut bytes)?;
    Ok(bytes.to_vec())
}

/// Plays a playlist in Spotify on this PC, and opens Spotify first if it has to.
/// Runs `waiting` if that's going to take a moment.
pub fn play(uri: &str, waiting: impl Fn()) -> Result<()> {
    let pick = LATEST_PICK.fetch_add(1, Ordering::Relaxed) + 1;
    let what = JsonObject::new()?;
    let uri = JsonValue::CreateStringValue(&HSTRING::from(uri))?;
    what.SetNamedValue(h!("context_uri"), &uri)?;
    let what = what.Stringify()?.to_string_lossy();

    let start = Instant::now();
    if !spotify_app::is_running()? {
        waiting();
        spotify_app::open()?;
        thread::sleep(TRY_AGAIN_AFTER);
    }
    // A Spotify that has only just opened isn't ready yet, so keep trying.
    while start.elapsed() < OPEN_TIME {
        if let Some(id) = find_this_pc()? {
            let page = format!("{PLAY_PAGE}?device_id={id}");
            let (status, answer) = ask(HttpMethod::Put()?, &page, Some(&what))?;
            // 404 means "not ready", and 500 or more is trouble at their end.
            if status != HttpStatusCode::NotFound && status.0 < 500 {
                return check(status, &answer);
            }
        }
        waiting();
        thread::sleep(TRY_AGAIN_AFTER);
        if LATEST_PICK.load(Ordering::Relaxed) != pick {
            return Ok(()); // you've picked something else since
        }
    }
    Err(problem(
        "Spotify didn't answer. Play any song there, then try again.",
    ))
}

/// Finds Spotify's number for this PC, or `None` if Spotify isn't ready here.
fn find_this_pc() -> Result<Option<String>> {
    let (answer, pc_name) = get_devices()?;
    pick_device(&answer, &pc_name)
}

/// Gets everything you have Spotify open on, and this PC's name.
fn get_devices() -> Result<(JsonObject, String)> {
    let (status, answer) = ask(HttpMethod::Get()?, DEVICES_PAGE, None)?;
    check(status, &answer)?;
    let pc_name = std::env::var("COMPUTERNAME").unwrap_or_default();
    Ok((answer, pc_name))
}

/// Picks the device with this PC's name. If none has it but there's only one
/// computer, it must be that one.
fn pick_device(answer: &JsonObject, pc_name: &str) -> Result<Option<String>> {
    let pc_name = pc_name.to_lowercase();
    let mut computers = Vec::new();
    for item in answer.GetNamedArray(h!("devices"))? {
        let device = item.GetObject()?;
        let read = |name: &HSTRING| {
            let text = device.GetNamedString(name).unwrap_or_default();
            text.to_string_lossy()
        };
        let id = read(h!("id"));
        if id.is_empty() || !read(h!("type")).eq_ignore_ascii_case("computer") {
            continue;
        }
        // Windows shortens this name to 15 letters, but Spotify might not.
        if !pc_name.is_empty() && read(h!("name")).to_lowercase().starts_with(&pc_name) {
            return Ok(Some(id));
        }
        computers.push(id);
    }
    Ok(if computers.len() == 1 {
        computers.pop()
    } else {
        None
    })
}

/// Finds Spotify on this PC and its volume, or `None` if we can't control that.
pub fn find_speaker() -> Result<Option<Speaker>> {
    let (answer, pc_name) = get_devices()?;
    pick_speaker(&answer, &pc_name)
}

fn pick_speaker(answer: &JsonObject, pc_name: &str) -> Result<Option<Speaker>> {
    let Some(id) = pick_device(answer, pc_name)? else {
        return Ok(None);
    };
    for item in answer.GetNamedArray(h!("devices"))? {
        let device = item.GetObject()?;
        if device.GetNamedString(h!("id")).unwrap_or_default() != id.as_str() {
            continue;
        }
        let can_change = device
            .GetNamedBoolean(h!("supports_volume"))
            .unwrap_or(true);
        // This is empty if Spotify doesn't know, which gives an error here.
        let volume = device.GetNamedNumber(h!("volume_percent"));
        if can_change && let Ok(volume) = volume {
            let volume = volume.clamp(0.0, 100.0) as u32;
            return Ok(Some(Speaker { id, volume }));
        }
    }
    Ok(None)
}

/// Asks Spotify what's playing, or `None` if nothing is.
pub fn get_playing() -> Result<Option<Playing>> {
    let (status, answer) = ask(HttpMethod::Get()?, PLAYER_PAGE, None)?;
    check(status, &answer)?;
    Ok(read_playing(&answer))
}

fn read_playing(answer: &JsonObject) -> Option<Playing> {
    let uri = |part: Result<JsonObject>| {
        let uri = part.ok()?.GetNamedString(h!("uri")).ok()?;
        let uri = uri.to_string_lossy();
        // Your own files have no page on Spotify.
        (!uri.starts_with("spotify:local")).then_some(uri)
    };
    let item = answer.GetNamedObject(h!("item")).ok()?;
    let title = item.GetNamedString(h!("name")).ok()?;
    let show = || item.GetNamedObject(h!("show"));
    let artist = item
        .GetNamedArray(h!("artists"))
        .and_then(|artists| artists.GetObjectAt(0));
    let album = item.GetNamedObject(h!("album"));
    // This is empty if it's playing a song by itself. It can also be an album.
    let from = uri(answer.GetNamedObject(h!("context")));
    Some(Playing {
        title: title.to_string_lossy(),
        artist: uri(artist.or_else(|_| show())),
        album: uri(album.or_else(|_| show())),
        song: uri(Ok(item)),
        playlist: from.filter(|uri| uri.contains(":playlist:")),
    })
}

/// Changes Spotify's own volume, from 0 to 100.
pub fn set_volume(id: &str, volume: u32) -> Result<Change> {
    let page = format!("{VOLUME_PAGE}?volume_percent={volume}&device_id={id}");
    // Everything it needs is in the address, so the details stay empty.
    let (status, answer) = ask(HttpMethod::Put()?, &page, Some("{}"))?;
    if status == HttpStatusCode::NotFound {
        return Ok(Change::NotReady);
    }
    match check(status, &answer) {
        Err(error) if status == HttpStatusCode::Forbidden && error.code() != ENDED => {
            Ok(Change::NotAllowed)
        }
        result => result.map(|()| Change::Done),
    }
}

/// Gets a key that works for a while, or the one we already have.
fn short_key() -> Result<String> {
    // If another thread crashed while it had this, carry on regardless.
    let mut saved = SHORT_KEY.lock().unwrap_or_else(|error| error.into_inner());
    if let Some((key, since)) = &*saved
        && since.elapsed() < KEY_TIME
    {
        return Ok(key.clone());
    }
    let account = saved_account()?;
    let answer = ask_for_key(&[
        ("grant_type", "refresh_token"),
        ("refresh_token", &account.key),
        ("client_id", &account.client_id),
    ])?;
    // Sometimes the long-lived key gets replaced too, and the old one stops.
    if let Ok(key) = answer.GetNamedString(h!("refresh_token")) {
        let key = key.to_string_lossy();
        save_account(&Account { key, ..account })?;
    }
    let key = answer.GetNamedString(h!("access_token"))?.to_string_lossy();
    *saved = Some((key.clone(), Instant::now()));
    Ok(key)
}

fn forget_short_key() {
    *SHORT_KEY.lock().unwrap_or_else(|error| error.into_inner()) = None;
}

/// Sends a form to Spotify's page for keys.
fn post(details: &[(&str, &str)]) -> Result<(HttpStatusCode, JsonObject)> {
    let page = Uri::CreateUri(&HSTRING::from(KEY_PAGE))?;
    let request = HttpRequestMessage::Create(&HttpMethod::Post()?, &page)?;
    request.SetContent(
        &HttpStringContent::CreateFromStringWithEncodingAndMediaType(
            &HSTRING::from(form(details)?),
            UnicodeEncoding::Utf8,
            h!("application/x-www-form-urlencoded"),
        )?,
    )?;
    send(&request)
}

fn ask_for_key(details: &[(&str, &str)]) -> Result<JsonObject> {
    let (status, answer) = post(details)?;
    if status == HttpStatusCode::Ok {
        return Ok(answer);
    }
    let reason = answer.GetNamedString(h!("error")).unwrap_or_default();
    if reason == "invalid_grant" {
        // It has run out, which happens every six months, or was cancelled.
        return Err(Error::new(ENDED, "Your sign-in has ended. Sign in again."));
    }
    Err(problem(&format!(
        "Spotify refused to sign in: {}",
        reason.to_string_lossy()
    )))
}

/// Asks Spotify for something that needs a key. `details` is sent along with it.
fn ask(
    method: HttpMethod,
    page: &str,
    details: Option<&str>,
) -> Result<(HttpStatusCode, JsonObject)> {
    let page = Uri::CreateUri(&HSTRING::from(page))?;
    let request = HttpRequestMessage::Create(&method, &page)?;
    let key = HSTRING::from(format!("Bearer {}", short_key()?));
    request.Headers()?.Append(h!("Authorization"), &key)?;
    if let Some(details) = details {
        request.SetContent(
            &HttpStringContent::CreateFromStringWithEncodingAndMediaType(
                &HSTRING::from(details),
                UnicodeEncoding::Utf8,
                h!("application/json"),
            )?,
        )?;
    }
    send(&request)
}

/// Turns a refusal from Spotify into an error.
fn check(status: HttpStatusCode, answer: &JsonObject) -> Result<()> {
    // Everything from 200 to 299 means that it worked.
    if (200..300).contains(&status.0) {
        return Ok(());
    }
    if status == HttpStatusCode::Unauthorized {
        forget_short_key(); // so that the next try gets a new one
    }
    let reason = reason(answer);
    // An older sign-in may be from before we asked for all of our permissions.
    // Spotify has two ways of saying so.
    let lower = reason.to_lowercase();
    if lower.contains("permissions missing") || lower.contains("client scope") {
        return Err(Error::new(
            ENDED,
            "We need one more permission. Please sign in again.",
        ));
    }
    // Someone else's app only lets in the people on its list.
    if lower.contains("not registered") || lower.contains("not be registered") {
        return Err(problem(
            "You aren't on this app's list. Ask its owner to add your Spotify email.",
        ));
    }
    Err(problem(&format!("Spotify said no: {reason}")))
}

/// Spotify's own words for why it refused.
fn reason(answer: &JsonObject) -> String {
    answer
        .GetNamedObject(h!("error"))
        .and_then(|error| error.GetNamedString(h!("message")))
        .unwrap_or_default()
        .to_string_lossy()
}

fn client() -> Result<HttpClient> {
    let settings = HttpBaseProtocolFilter::new()?;
    // Otherwise Windows might open its own password window.
    settings.SetAllowUI(false)?;
    HttpClient::Create(&settings)
}

/// Sends a question to Spotify. Gives back how it went, and the answer.
fn send(request: &HttpRequestMessage) -> Result<(HttpStatusCode, JsonObject)> {
    let response = client()?.SendRequestAsync(request)?.join()?;
    let text = response.Content()?.ReadAsStringAsync()?.join()?;
    Ok((response.StatusCode()?, read_reply(&text)?))
}

/// Some answers are empty, and some refusals are only a sentence. That sentence
/// goes where the reason usually is.
fn read_reply(text: &HSTRING) -> Result<JsonObject> {
    if let Ok(answer) = JsonObject::Parse(text) {
        return Ok(answer);
    }
    let (answer, error) = (JsonObject::new()?, JsonObject::new()?);
    let sentence: String = text
        .to_string_lossy()
        .chars()
        .take(LONGEST_REASON)
        .collect();
    let sentence = JsonValue::CreateStringValue(&HSTRING::from(sentence))?;
    error.SetNamedValue(h!("message"), &sentence)?;
    answer.SetNamedValue(h!("error"), &error)?;
    Ok(answer)
}

/// Waits for Spotify to send your browser back to us, with a code.
fn wait_for_code(listener: &TcpListener, state: &str, stop: &AtomicBool) -> Result<String> {
    // Don't get stuck waiting, so that we can give up in the end.
    listener.set_nonblocking(true)?;
    let start = Instant::now();
    while start.elapsed() < SIGN_IN_TIME && !stop.load(Ordering::Relaxed) {
        match listener.accept() {
            // Browsers sometimes connect for other reasons, so keep going until
            // it's the visit we want.
            Ok((visitor, _)) => {
                if let Some(answer) = read_visit(visitor, state) {
                    return answer;
                }
            }
            Err(error) if error.kind() == ErrorKind::WouldBlock => thread::sleep(CHECK_EVERY),
            Err(error) => return Err(error.into()),
        }
    }
    Err(problem("Nobody signed in, so this stopped waiting."))
}

/// Reads what a browser asked for. `None` means it wasn't Spotify's answer.
fn read_visit(mut visitor: TcpStream, state: &str) -> Option<Result<String>> {
    visitor.set_nonblocking(false).ok()?;
    visitor.set_read_timeout(Some(READ_TIME)).ok()?;
    let mut lines = BufReader::new((&visitor).take(READ_LIMIT)).lines();
    // The first line looks like "GET /callback?code=abc&state=xyz HTTP/1.1".
    let first = lines.next()?.ok()?;
    // Read up to the blank line at the end, or the browser shows an error.
    while !lines.next()?.ok()?.is_empty() {}

    let answer = first
        .strip_prefix("GET /callback?")
        .and_then(|rest| rest.split(' ').next())
        .and_then(|details| read_answer(details, state));
    let (status, message) = match &answer {
        Some(Ok(_)) => ("200 OK", "All done. You can close this tab."),
        Some(Err(_)) => ("200 OK", "Not connected. You can close this tab."),
        None => ("404 Not Found", "There's nothing here."),
    };
    let page = format!(
        "<!DOCTYPE html><title>Offbeat</title><body style=\"background:#121316;\
         color:#f2f1ee;font:14px monospace;padding:32px\">{message}"
    );
    let length = page.len();
    let _ = write!(
        visitor,
        "HTTP/1.1 {status}\r\nContent-Type: text/html\r\nContent-Length: {length}\r\n\
         Connection: close\r\n\r\n{page}"
    );
    answer
}

/// Finds the code in Spotify's answer, if the answer is really for us.
fn read_answer(details: &str, state: &str) -> Option<Result<String>> {
    let details = WwwFormUrlDecoder::CreateWwwFormUrlDecoder(&HSTRING::from(details)).ok()?;
    // Gives an error if there's nothing with that name.
    let find = |name: &HSTRING| details.GetFirstValueByName(name);
    if find(h!("state")).ok()? != state {
        return None;
    }
    if find(h!("error")).is_ok() {
        return Some(Err(problem("You didn't let us connect to Spotify.")));
    }
    Some(find(h!("code")).map(|code| code.to_string_lossy()))
}

/// Joins names and values like "a=1&b=2", the way web pages want them.
fn form(details: &[(&str, &str)]) -> Result<String> {
    let mut parts = Vec::new();
    for (name, value) in details {
        // Swaps anything with a special meaning, so a space becomes "%20".
        let value = Uri::EscapeComponent(&HSTRING::from(*value))?.to_string_lossy();
        parts.push(format!("{name}={value}"));
    }
    Ok(parts.join("&"))
}

/// 64 letters and numbers that nobody could guess.
fn random_text() -> Result<String> {
    to_text(&CryptographicBuffer::GenerateRandom(48)?)
}

/// Scrambles some text in a way that can't be undone.
fn scramble(text: &str) -> Result<String> {
    let text = HSTRING::from(text);
    let bytes = CryptographicBuffer::ConvertStringToBinary(&text, BinaryStringEncoding::Utf8)?;
    to_text(&HashAlgorithmProvider::OpenAlgorithm(h!("SHA256"))?.HashData(&bytes)?)
}

/// Writes bytes as text, using only characters that are safe in a web address.
fn to_text(bytes: &IBuffer) -> Result<String> {
    let text = CryptographicBuffer::EncodeToBase64String(bytes)?.to_string_lossy();
    Ok(text.replace('+', "-").replace('/', "_").replace('=', ""))
}

pub fn open_browser(page: &str) -> Result<()> {
    open_link(page).map_err(|_| problem("I couldn't open your browser."))
}

/// Opens a link in whichever app it belongs to.
pub fn open_link(link: &str) -> Result<()> {
    let link = HSTRING::from(link);
    let opened = unsafe { ShellExecuteW(None, w!("open"), &link, None, None, SW_SHOWNORMAL) };
    // For historical reasons, numbers up to 32 mean that it failed.
    if opened.0 as usize <= 32 {
        return Err(problem("Nothing could open that link."));
    }
    Ok(())
}

fn saved_account() -> Result<Account> {
    let mut found = std::ptr::null_mut();
    unsafe {
        if let Err(error) = CredReadW(ENTRY, CRED_TYPE_GENERIC, None, &mut found) {
            if error.code() == ERROR_NOT_FOUND.to_hresult() {
                return Err(Error::new(ENDED, "Not connected to Spotify yet."));
            }
            return Err(error);
        }
        // Copy everything out before giving the memory back.
        let entry = &*found;
        let key =
            std::slice::from_raw_parts(entry.CredentialBlob, entry.CredentialBlobSize as usize);
        let key = String::from_utf8_lossy(key).into_owned();
        let client_id = entry.UserName.to_string().unwrap_or_default();
        CredFree(found.cast());
        Ok(Account { client_id, key })
    }
}

fn save_account(account: &Account) -> Result<()> {
    // Windows wants text that ends with a zero, and that it's allowed to change.
    let mut client_id: Vec<u16> = account.client_id.encode_utf16().chain([0]).collect();
    let mut key = account.key.clone().into_bytes();
    let entry = CREDENTIALW {
        Type: CRED_TYPE_GENERIC,
        TargetName: PWSTR(ENTRY.0.cast_mut()),
        UserName: PWSTR(client_id.as_mut_ptr()),
        CredentialBlob: key.as_mut_ptr(),
        CredentialBlobSize: key.len() as u32,
        // Stays after a restart, but only for you, and only on this PC.
        Persist: CRED_PERSIST_LOCAL_MACHINE,
        ..Default::default()
    };
    unsafe { CredWriteW(&entry, 0) }
}

/// Forgets your sign-in.
pub fn disconnect() -> Result<()> {
    forget_short_key();
    unsafe { CredDeleteW(ENTRY, CRED_TYPE_GENERIC, None) }
}

fn problem(message: &str) -> Error {
    Error::new(E_FAIL, message)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn asks_you_to_sign_in_again_for_a_new_permission() {
        let kind = |status, message: &str| {
            let text = format!(r#"{{"error":{{"message":"{message}"}}}}"#);
            let answer = JsonObject::Parse(&HSTRING::from(text)).unwrap();
            check(status, &answer).unwrap_err().code()
        };
        let (no_key, not_allowed) = (HttpStatusCode::Unauthorized, HttpStatusCode::Forbidden);
        assert_eq!(kind(no_key, "Permissions missing"), ENDED);
        assert_eq!(kind(not_allowed, "Insufficient client scope"), ENDED);
        assert_eq!(kind(not_allowed, "Premium required"), E_FAIL);
    }

    #[test]
    fn understands_a_refusal_that_is_only_a_sentence() {
        let told = |text: &str| {
            let answer = read_reply(&HSTRING::from(text)).unwrap();
            check(HttpStatusCode::Forbidden, &answer)
                .unwrap_err()
                .message()
        };
        assert!(told("User not registered in the Developer Dashboard").contains("Ask its owner"));
        assert!(told("Too tired").ends_with("Too tired"));
        assert!(check(HttpStatusCode::NoContent, &read_reply(h!("")).unwrap()).is_ok());
    }

    #[test]
    fn scrambles_like_the_official_example() {
        // From the standard that Spotify follows, RFC 7636.
        let scrambled = scramble("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk").unwrap();
        assert_eq!(scrambled, "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM");
    }

    #[test]
    fn makes_secrets_of_the_right_length() {
        let secret = random_text().unwrap();
        assert_eq!(secret.len(), 64);
        assert_ne!(secret, random_text().unwrap());
    }

    #[test]
    fn address_has_our_port() {
        assert!(ADDRESS.contains(&format!(":{PORT}/")));
    }

    #[test]
    fn escapes_special_characters() {
        let text = form(&[("a", "x y&z"), ("b", "http://127.0.0.1:80/")]).unwrap();
        assert_eq!(text, "a=x%20y%26z&b=http%3A%2F%2F127.0.0.1%3A80%2F");
    }

    #[test]
    fn finds_the_volume_on_this_pc() {
        let find = |details: &str| {
            let text = format!(
                r#"{{"devices":[{{"id":"p","type":"Smartphone","name":"Phone","volume_percent":9}},
                {{"id":"a","type":"Computer","name":"My-PC",{details}}}]}}"#
            );
            let answer = JsonObject::Parse(&HSTRING::from(text)).unwrap();
            let speaker = pick_speaker(&answer, "MY-PC").unwrap();
            speaker.map(|speaker| (speaker.id, speaker.volume))
        };
        let ours = Some(("a".to_string(), 59));
        assert_eq!(find(r#""volume_percent":59,"supports_volume":true"#), ours);
        assert_eq!(find(r#""volume_percent":59,"supports_volume":false"#), None);
        assert_eq!(
            find(r#""volume_percent":null,"supports_volume":true"#),
            None
        );
    }

    #[test]
    fn finds_out_where_a_song_comes_from() {
        let read = |text: &str| read_playing(&JsonObject::Parse(&HSTRING::from(text)).unwrap());
        let playing = |song: &str, artist: &str, album: &str, playlist: &str| {
            let uri = |uri: &str| (!uri.is_empty()).then(|| format!("spotify:{uri}"));
            Some(Playing {
                title: "Song".to_string(),
                song: uri(song),
                artist: uri(artist),
                album: uri(album),
                playlist: uri(playlist),
            })
        };
        let song = r#""item":{"name":"Song","uri":"spotify:track:t","album":{"uri":"spotify:album:a"},
            "artists":[{"uri":"spotify:artist:1"},{"uri":"spotify:artist:2"}]}"#;
        let list = r#""context":{"uri":"spotify:playlist:p"}"#;
        let both = playing("track:t", "artist:1", "album:a", "playlist:p");
        assert_eq!(read(&format!("{{{list},{song}}}")), both);
        let no_list = playing("track:t", "artist:1", "album:a", "");
        assert_eq!(read(&format!(r#"{{"context":null,{song}}}"#)), no_list);
        let from_album = r#""context":{"uri":"spotify:album:a"}"#;
        assert_eq!(read(&format!("{{{from_album},{song}}}")), no_list);
        let podcast =
            r#"{"item":{"name":"Song","uri":"spotify:episode:e","show":{"uri":"spotify:show:s"}}}"#;
        assert_eq!(read(podcast), playing("episode:e", "show:s", "show:s", ""));
        let your_file = r#"{"item":{"name":"Song","uri":"spotify:local:x","album":{"uri":null},
            "artists":[]}}"#;
        assert_eq!(read(your_file), playing("", "", "", ""));
        // An advert, and nothing at all.
        assert_eq!(read(r#"{"item":null}"#), None);
        assert_eq!(read("{}"), None);
    }

    #[test]
    fn picks_spotify_on_this_pc() {
        let pick = |devices: &str| {
            let text = format!(r#"{{"devices":[{devices}]}}"#);
            let answer = JsonObject::Parse(&HSTRING::from(text)).unwrap();
            pick_device(&answer, "MY-PC").unwrap()
        };
        let phone = r#"{"id":"p","type":"Smartphone","name":"My-PC"}"#;
        let ours = r#"{"id":"a","type":"Computer","name":"My-PC"}"#;
        let other = r#"{"id":"b","type":"Computer","name":"Laptop"}"#;
        let another = r#"{"id":null,"type":"Computer","name":"My-PC"}"#;
        assert_eq!(pick(""), None);
        assert_eq!(pick(phone), None);
        assert_eq!(pick(&[phone, other, ours].join(",")).as_deref(), Some("a"));
        assert_eq!(pick(&[phone, other].join(",")).as_deref(), Some("b"));
        assert_eq!(pick(another), None);
    }

    #[test]
    fn reads_playlists_and_ignores_strange_addresses() {
        let read = |next: &str| {
            let covers = r#"[{"url":"https://big"},{"url":"https://small"}]"#;
            let text = format!(
                r#"{{"items":[{{"name":"Gym","uri":"a","images":{covers}}},null,
                    {{"name":"New","uri":"b","images":null}}],"next":{next}}}"#
            );
            let mut playlists = Vec::new();
            let page = JsonObject::Parse(&HSTRING::from(text)).unwrap();
            (read_page(&page, &mut playlists).unwrap(), playlists)
        };
        let (next, playlists) = read("null");
        assert_eq!(next, None);
        assert_eq!(playlists.len(), 2);
        assert_eq!(playlists[0].cover, "https://small");
        assert_eq!(playlists[1].cover, "");
        assert_eq!(read(r#""https://example.com/""#).0, None);
        let more = "https://api.spotify.com/v1/me/playlists?offset=50";
        assert_eq!(read(&format!("\"{more}\"")).0, Some(more.to_string()));
    }

    #[test]
    fn waits_for_the_right_visit() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let browser = thread::spawn(move || {
            let visit = |page: &str| {
                let mut stream = TcpStream::connect(address).unwrap();
                write!(stream, "GET {page} HTTP/1.1\r\nHost: test\r\n\r\n").unwrap();
                let mut reply = String::new();
                stream.read_to_string(&mut reply).unwrap();
                reply
            };
            drop(TcpStream::connect(address).unwrap()); // says nothing at all
            assert!(visit("/favicon.ico").contains("404"));
            assert!(visit("/callback?code=bad&state=wrong").contains("404"));
            assert!(visit("/callback?code=a%2Fb&state=right").contains("All done"));
        });
        assert_eq!(
            wait_for_code(&listener, "right", &AtomicBool::new(false)).unwrap(),
            "a/b"
        );
        // Once it's told to stop, it doesn't wait at all.
        assert!(wait_for_code(&listener, "right", &AtomicBool::new(true)).is_err());
        browser.join().unwrap();
    }

    #[test]
    fn notices_if_you_say_no() {
        let answer = read_answer("error=access_denied&state=right", "right");
        assert!(answer.unwrap().is_err());
    }
}
