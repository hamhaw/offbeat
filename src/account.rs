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
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use windows::Data::Json::{JsonObject, JsonValueType};
use windows::Foundation::{Uri, WwwFormUrlDecoder};
use windows::Security::Cryptography::Core::HashAlgorithmProvider;
use windows::Security::Cryptography::{BinaryStringEncoding, CryptographicBuffer};
use windows::Storage::Streams::{IBuffer, UnicodeEncoding};
use windows::Web::Http::Filters::HttpBaseProtocolFilter;
use windows::Web::Http::{HttpClient, HttpMethod, HttpRequestMessage, HttpStringContent};
use windows::Win32::Foundation::{E_ACCESSDENIED, E_FAIL, ERROR_NOT_FOUND};
use windows::Win32::Security::Credentials::{
    CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC, CREDENTIALW, CredDeleteW, CredFree, CredReadW,
    CredWriteW,
};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{Error, HRESULT, HSTRING, PCWSTR, PWSTR, Result, h, w};

const SIGN_IN_PAGE: &str = "https://accounts.spotify.com/authorize";
const KEY_PAGE: &str = "https://accounts.spotify.com/api/token";
/// Everything that needs a key is under here.
const API: &str = "https://api.spotify.com/";
const PLAYLISTS_PAGE: &str = "https://api.spotify.com/v1/me/playlists?limit=50";

/// What we ask to be allowed to do: see your playlists, and play one.
const PERMISSIONS: &str = "playlist-read-private user-modify-playback-state";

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

/// The name of our entry in Credential Manager.
const ENTRY: PCWSTR = w!("spotify-dash");

/// What Credential Manager keeps for us.
struct Account {
    /// Says which Spotify developer app we are. This one isn't a secret.
    client_id: String,
    /// The long-lived key, which gets us a new short-lived one each time.
    key: String,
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
            "Spotify doesn't know that ID. Did you copy the secret?",
        ))
    } else {
        Err(problem("Spotify couldn't check that ID. Try again."))
    }
}

/// The Client ID you signed in with, or `None` if you haven't.
pub fn saved_id() -> Option<String> {
    saved_account().ok().map(|account| account.client_id)
}

/// Gets the names of all your playlists.
pub fn get_playlists() -> Result<Vec<String>> {
    let key = short_key()?;
    let mut names = Vec::new();
    // Spotify sends 50 at a time, along with where to find the next 50.
    let mut next = Some(PLAYLISTS_PAGE.to_string());
    while let Some(page) = next {
        let answer = get(&page, &key)?;
        next = read_page(&answer, &mut names)?;
    }
    Ok(names)
}

/// Adds one page's playlists to `names`, and says where the next page is.
fn read_page(answer: &JsonObject, names: &mut Vec<String>) -> Result<Option<String>> {
    for item in answer.GetNamedArray(h!("items"))? {
        // Spotify sometimes leaves gaps in the list.
        if item.ValueType()? == JsonValueType::Object {
            let name = item.GetObject()?.GetNamedString(h!("name"))?;
            names.push(name.to_string_lossy());
        }
    }
    let next = answer.GetNamedValue(h!("next"))?;
    if next.ValueType()? != JsonValueType::String {
        return Ok(None);
    }
    // Our key goes along with the question, so only ever send it to Spotify.
    let next = next.GetString()?.to_string_lossy();
    Ok(next.starts_with(API).then_some(next))
}

/// Gets a key that works for the next hour.
fn short_key() -> Result<String> {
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
    Ok(answer.GetNamedString(h!("access_token"))?.to_string_lossy())
}

/// Sends a form to Spotify's page for keys.
fn post(details: &[(&str, &str)]) -> Result<(bool, JsonObject)> {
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
    let (worked, answer) = post(details)?;
    if worked {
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

fn get(page: &str, key: &str) -> Result<JsonObject> {
    let page = Uri::CreateUri(&HSTRING::from(page))?;
    let request = HttpRequestMessage::Create(&HttpMethod::Get()?, &page)?;
    let key = HSTRING::from(format!("Bearer {key}"));
    request.Headers()?.Append(h!("Authorization"), &key)?;
    let (worked, answer) = send(&request)?;
    if worked {
        return Ok(answer);
    }
    let reason = answer
        .GetNamedObject(h!("error"))
        .and_then(|error| error.GetNamedString(h!("message")))
        .unwrap_or_default();
    Err(problem(&format!(
        "Spotify said no: {}",
        reason.to_string_lossy()
    )))
}

/// Sends a question to Spotify. Gives back whether it worked, and the answer.
fn send(request: &HttpRequestMessage) -> Result<(bool, JsonObject)> {
    let settings = HttpBaseProtocolFilter::new()?;
    // Otherwise Windows might open its own password window.
    settings.SetAllowUI(false)?;
    let client = HttpClient::Create(&settings)?;
    let response = client.SendRequestAsync(request)?.join()?;
    let text = response.Content()?.ReadAsStringAsync()?.join()?;
    // An error might not come with any details, so make do without.
    let answer = JsonObject::Parse(&text).or_else(|_| JsonObject::new())?;
    Ok((response.IsSuccessStatusCode()?, answer))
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
        "<!DOCTYPE html><title>Spotify dash</title><body style=\"background:#121316;\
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
    let page = HSTRING::from(page);
    let opened = unsafe { ShellExecuteW(None, w!("open"), &page, None, None, SW_SHOWNORMAL) };
    // For historical reasons, numbers up to 32 mean that it failed.
    if opened.0 as usize <= 32 {
        return Err(problem("I couldn't open your browser."));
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
    unsafe { CredDeleteW(ENTRY, CRED_TYPE_GENERIC, None) }
}

fn problem(message: &str) -> Error {
    Error::new(E_FAIL, message)
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn reads_playlists_and_ignores_strange_addresses() {
        let read = |next: &str| {
            let text = format!(r#"{{"items":[{{"name":"Gym"}},null],"next":{next}}}"#);
            let mut names = Vec::new();
            let page = JsonObject::Parse(&HSTRING::from(text)).unwrap();
            (read_page(&page, &mut names).unwrap(), names)
        };
        assert_eq!(read("null"), (None, vec!["Gym".to_string()]));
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
