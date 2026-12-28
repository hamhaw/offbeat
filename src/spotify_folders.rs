// Reads the folders you made in the Spotify app, so we can copy them.
//
// Spotify doesn't offer these to other apps, but it keeps a copy on this PC, in
// a kind of database called LevelDB. This only ever reads it. None of this is
// official, so if copying stops working after a Spotify update, look here first.
//
// The database is a folder with two kinds of files. New changes go in a `.log`
// file, and older ones in sorted `.ldb` tables. Each entry has a key, a value
// and a number that goes up with every change. We want the newest entry whose
// key ends in "rootlist", which has all your playlists and folders in order.

use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

#[derive(Debug, PartialEq)]
pub struct SpotifyFolder {
    /// Spotify's own number for it, which stays the same if you rename it.
    pub id: String,
    pub name: String,
    pub uris: Vec<String>,
}

/// An entry's number and its value.
type Entry = (u64, Vec<u8>);

/// How the keys start that we're looking for, and how they end.
const KEY_START: &[u8] = b"!pl#slc#";
const KEY_END: &[u8] = b":rootlist#";

/// Every table ends with 48 bytes that say where its index is. The last 8 of
/// those are always the same.
const FOOTER_SIZE: usize = 48;
const TABLE_MARK: [u8; 8] = [0x57, 0xfb, 0x80, 0x8b, 0x24, 0x75, 0x47, 0xdb];
/// No block should be anywhere near this big, so if one says it is, it's damaged.
const BIGGEST_BLOCK: usize = 64 << 20;
/// Logs are written in pieces that never cross a multiple of this size.
const LOG_PAGE: usize = 32768;

/// Finds the folders of the account that these playlists belong to. Gives back
/// an empty list if there aren't any, or if we can't read them.
pub fn read(my_playlists: &[String]) -> Vec<SpotifyFolder> {
    let mut best = (0, Vec::new());
    for database in databases() {
        let Some((_, value)) = newest_list(&database) else {
            continue;
        };
        let (folders, playlists) = read_list(&value);
        // More people may use Spotify on this PC, so pick the best match.
        let is_mine = |uri: &&String| my_playlists.contains(uri);
        let matching = playlists.iter().filter(is_mine).count();
        if matching > best.0 {
            best = (matching, folders);
        }
    }
    best.1
}

/// There's one database for each account that has signed in on this PC.
fn databases() -> Vec<PathBuf> {
    let Some(home) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from) else {
        return Vec::new();
    };
    // The second one is for Spotify from the Microsoft Store.
    let places = [
        home.join("Spotify"),
        home.join("Packages/SpotifyAB.SpotifyMusic_zpdnekdrzrea0/LocalState/Spotify"),
    ];
    let mut databases = Vec::new();
    for place in places {
        for user in fs::read_dir(place.join("Users"))
            .into_iter()
            .flatten()
            .flatten()
        {
            databases.push(user.path().join("primary.ldb"));
        }
    }
    databases
}

/// Looks through all files of a database for the newest list.
fn newest_list(database: &Path) -> Option<Entry> {
    let mut newest = None;
    for file in fs::read_dir(database).ok()?.flatten() {
        let path = file.path();
        // Skip what we can't read. Spotify may be tidying up at the same time.
        match path.extension().and_then(|kind| kind.to_str()) {
            Some("ldb") => _ = search_table(&path, &mut newest),
            Some("log") => {
                if let Ok(log) = fs::read(&path) {
                    search_log(&log, &mut newest);
                }
            }
            _ => {}
        }
    }
    newest
}

/// Keeps this entry if it's a list, and newer than the one we have.
fn keep_newest(newest: &mut Option<Entry>, key: &[u8], number: u64, value: &[u8]) {
    let is_list = key.starts_with(KEY_START) && key.ends_with(KEY_END);
    if is_list && newest.as_ref().is_none_or(|(other, _)| number > *other) {
        *newest = Some((number, value.to_vec()));
    }
}

/// Searches a table. `None` means that something in it wasn't as expected.
///
/// Tables can be big, but they're sorted, and have an index with the last key of
/// each block. That way we only have to read the blocks that could have our key.
fn search_table(path: &Path, newest: &mut Option<Entry>) -> Option<()> {
    let mut file = File::open(path).ok()?;
    file.seek(SeekFrom::End(-(FOOTER_SIZE as i64))).ok()?;
    let mut footer = [0; FOOTER_SIZE];
    file.read_exact(&mut footer).ok()?;
    if !footer.ends_with(&TABLE_MARK) {
        return None;
    }
    let mut footer = Reader(&footer);
    // The first two numbers are about something we don't need.
    footer.number()?;
    footer.number()?;
    let index = read_block(&mut file, &mut footer)?;
    for (last_key, place) in entries(&index)? {
        if last_key.as_slice() < KEY_START {
            continue; // everything in this block comes before our key
        }
        let block = read_block(&mut file, &mut Reader(&place))?;
        for (key, value) in entries(&block)? {
            // The last 8 bytes are the entry's number, and one byte for its kind.
            let (key, end) = key.split_last_chunk::<8>()?;
            keep_newest(newest, key, u64::from_le_bytes(*end) >> 8, &value);
        }
        if !last_key.starts_with(KEY_START) {
            break; // we've gone past our key
        }
    }
    Some(())
}

/// Reads one block of a table. `place` has where it starts and how long it is.
fn read_block(file: &mut File, place: &mut Reader) -> Option<Vec<u8>> {
    let start = place.number()?;
    let size = place.length()?;
    if size > BIGGEST_BLOCK {
        return None;
    }
    file.seek(SeekFrom::Start(start)).ok()?;
    // After the block, one more byte says whether it's compressed.
    let mut block = vec![0; size + 1];
    file.read_exact(&mut block).ok()?;
    match block.pop()? {
        0 => Some(block),
        1 => unpack(&block),
        _ => None,
    }
}

/// Splits a block into its keys and values.
fn entries(block: &[u8]) -> Option<Vec<(Vec<u8>, Vec<u8>)>> {
    // It ends with a list of shortcuts, which we don't need, and its length.
    let (rest, count) = block.split_last_chunk::<4>()?;
    let shortcuts = (u32::from_le_bytes(*count) as usize).checked_mul(4)?;
    let mut rest = Reader(rest.get(..rest.len().checked_sub(shortcuts)?)?);
    let mut entries = Vec::new();
    let mut key = Vec::new();
    while !rest.0.is_empty() {
        // A key only has what's different from the key before it.
        let same = rest.length()?;
        let different = rest.length()?;
        let value_size = rest.length()?;
        key.truncate(same);
        key.extend_from_slice(rest.take(different)?);
        entries.push((key.clone(), rest.take(value_size)?.to_vec()));
    }
    Some(entries)
}

/// Searches a log. It stops at the first thing that isn't as expected, as Spotify
/// may be halfway through writing the end.
fn search_log(log: &[u8], newest: &mut Option<Entry>) {
    let mut changes = Vec::new();
    for page in log.chunks(LOG_PAGE) {
        let mut page = Reader(page);
        // Each piece starts with 4 bytes to check it with, its size and its kind.
        while let Some(&[_, _, _, _, low, high, kind]) = page.take(7) {
            let size = u16::from_le_bytes([low, high]) as usize;
            let Some(piece) = page.take(size) else {
                break;
            };
            // Changes can be split up: 1 is a whole one, 2 a start and 4 an end.
            match kind {
                0 => break, // the rest of this page is empty
                1 | 2 => changes = piece.to_vec(),
                _ => changes.extend_from_slice(piece),
            }
            if kind == 1 || kind == 4 {
                search_changes(&changes, newest);
            }
        }
    }
}

/// Searches a group of changes that Spotify made at the same time.
fn search_changes(changes: &[u8], newest: &mut Option<Entry>) -> Option<()> {
    let mut rest = Reader(changes);
    let mut number = u64::from_le_bytes(rest.take(8)?.try_into().ok()?);
    rest.take(4)?; // how many changes there are
    while let Some(&[kind]) = rest.take(1) {
        let size = rest.length()?;
        let key = rest.take(size)?;
        // The other kind, 0, deletes something, so it has no value.
        if kind == 1 {
            let size = rest.length()?;
            keep_newest(newest, key, number, rest.take(size)?);
        }
        number += 1;
    }
    Some(())
}

/// Undoes Snappy, the compression that LevelDB uses. The data is a row of steps,
/// which either add new bytes, or repeat bytes from a bit earlier.
fn unpack(packed: &[u8]) -> Option<Vec<u8>> {
    let mut rest = Reader(packed);
    let size = rest.length()?;
    let mut unpacked = Vec::new();
    while let Some(&[step]) = rest.take(1) {
        let step = step as usize;
        // The lowest 2 bits say what kind of step this is.
        let (length, distance) = match step & 3 {
            0 => {
                let mut length = step >> 2;
                if length >= 60 {
                    // It didn't fit, so it's in the next few bytes instead.
                    length = rest.little_endian(length - 59)?;
                }
                unpacked.extend_from_slice(rest.take(length.checked_add(1)?)?);
                continue;
            }
            1 => (
                (step >> 2 & 7) + 4,
                (step >> 5 << 8) | rest.little_endian(1)?,
            ),
            2 => ((step >> 2) + 1, rest.little_endian(2)?),
            _ => ((step >> 2) + 1, rest.little_endian(4)?),
        };
        // One at a time, as it can repeat bytes that it has only just added.
        for _ in 0..length {
            let from = unpacked.len().checked_sub(distance)?;
            unpacked.push(*unpacked.get(from)?);
        }
    }
    (unpacked.len() == size).then_some(unpacked)
}

/// Finds the folders in a list, and all playlists, including the ones that aren't
/// in a folder.
///
/// A folder is a start and an end, with its playlists in between:
///   spotify:start-group:<id>:<name>
///   spotify:playlist:<id>
///   spotify:end-group:<id>
fn read_list(list: &[u8]) -> (Vec<SpotifyFolder>, Vec<String>) {
    const START: &[u8] = b"spotify:";
    let mut folders: Vec<SpotifyFolder> = Vec::new();
    let mut playlists = Vec::new();
    // Folders can be inside each other. These are the ones we're in right now, by
    // their place in `folders`.
    let mut inside = Vec::new();
    let mut rest = list;
    while !rest.is_empty() {
        if !rest.starts_with(START) {
            rest = &rest[1..];
            continue;
        }
        let is_letter = |byte: &&u8| byte.is_ascii_graphic();
        let size = rest.iter().take_while(is_letter).count();
        let (item, after) = rest.split_at(size);
        rest = after;
        let item = String::from_utf8_lossy(item);
        let parts: Vec<&str> = item.split(':').collect();
        match parts[1..] {
            ["start-group", id, name] => {
                inside.push(folders.len());
                folders.push(SpotifyFolder {
                    id: id.to_string(),
                    name: decode(name),
                    uris: Vec::new(),
                });
            }
            ["end-group", ..] => _ = inside.pop(),
            // Old ones also have the name of whoever made them.
            ["playlist", id] | ["user", _, "playlist", id] => {
                let uri = format!("spotify:playlist:{id}");
                if let Some(folder) = inside.last() {
                    folders[*folder].uris.push(uri.clone());
                }
                playlists.push(uri);
            }
            _ => {}
        }
    }
    (folders, playlists)
}

/// Names are written like in a web address: `+` for a space, and for special
/// letters a `%` with a number, such as `%C3%A9` for é.
fn decode(name: &str) -> String {
    let mut bytes = Vec::new();
    let mut rest = name.as_bytes();
    while let [first, after @ ..] = rest {
        rest = after;
        let code = after
            .get(..2)
            .and_then(|code| str::from_utf8(code).ok())
            .and_then(|code| u8::from_str_radix(code, 16).ok());
        match (first, code) {
            (b'%', Some(code)) => {
                bytes.push(code);
                rest = &after[2..];
            }
            (b'+', _) => bytes.push(b' '),
            _ => bytes.push(*first),
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

/// Goes through bytes from start to end. Everything gives back `None` once there
/// aren't enough left.
struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, count: usize) -> Option<&'a [u8]> {
        let (taken, rest) = self.0.split_at_checked(count)?;
        self.0 = rest;
        Some(taken)
    }

    /// Reads a number of 1 to 10 bytes. Each has 7 bits of it, and one that says
    /// whether there are more to come.
    fn number(&mut self) -> Option<u64> {
        let mut number = 0;
        for place in 0..10 {
            let byte = self.take(1)?[0];
            number |= u64::from(byte & 127) << (place * 7);
            if byte < 128 {
                return Some(number);
            }
        }
        None
    }

    fn length(&mut self) -> Option<usize> {
        self.number()?.try_into().ok()
    }

    /// Reads a number of a fixed size, with its smallest part first.
    fn little_endian(&mut self, size: usize) -> Option<usize> {
        let bytes = self.take(size)?;
        Some(
            bytes
                .iter()
                .rev()
                .fold(0, |number, byte| number << 8 | *byte as usize),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIST: &[u8] = b"\x0a\x12spotify:playlist:a\x12\
        \x0a\x20spotify:start-group:01:Rap+%F0%9F%94%A5+100%\x12\
        \x0a\x12spotify:playlist:b\x12\
        \x0a\x1cspotify:start-group:02:Old%3A\x12\
        \x0a\x1aspotify:user:me:playlist:c\x12\
        \x0a\x14spotify:end-group:02\x12\
        \x0a\x12spotify:playlist:d\x12\
        \x0a\x14spotify:end-group:01\x12\
        \x0a\x12spotify:playlist:e";

    #[test]
    fn finds_folders_in_a_list() {
        let folder = |id: &str, name: &str, uris: &[&str]| SpotifyFolder {
            id: id.to_string(),
            name: name.to_string(),
            uris: uris.iter().map(|uri| uri.to_string()).collect(),
        };
        let (folders, playlists) = read_list(LIST);
        let rap = ["spotify:playlist:b", "spotify:playlist:d"];
        assert_eq!(
            folders,
            [
                folder("01", "Rap 🔥 100%", &rap),
                folder("02", "Old:", &["spotify:playlist:c"]),
            ]
        );
        assert_eq!(playlists.len(), 5);
        assert_eq!(read_list(b"spotify:end-group:1 spotify:"), (vec![], vec![]));
    }

    #[test]
    fn unpacks_repeated_bytes() {
        // 4 new letters, then 6 that repeat from 2 back.
        let packed = [10, 3 << 2, b'a', b'b', b'c', b'd', 1 | (2 << 2), 2];
        assert_eq!(unpack(&packed).unwrap(), b"abcdcdcdcd");
        assert_eq!(unpack(&packed[..7]), None);
        assert_eq!(unpack(&[4, 1, 9]), None); // repeats from before the start
    }

    #[test]
    fn reads_shortened_keys() {
        // Two entries: "rap" is 1, and "rate" is 2. Then one shortcut.
        let block = b"\0\x03\x01rap1\x02\x02\x01te2\0\0\0\0\x01\0\0\0";
        let entry = |key: &[u8], value: &[u8]| (key.to_vec(), value.to_vec());
        let expected = [entry(b"rap", b"1"), entry(b"rate", b"2")];
        assert_eq!(entries(block).unwrap(), expected);
        assert_eq!(entries(b"\xff\xff\xff\xff"), None);
    }

    #[test]
    fn finds_the_newest_list_in_a_log() {
        let piece = |kind: u8, bytes: &[u8]| {
            let mut piece = vec![0; 4];
            piece.extend((bytes.len() as u16).to_le_bytes());
            piece.push(kind);
            piece.extend(bytes);
            piece
        };
        let change = |number: u64, value: &[u8]| {
            let key = b"!pl#slc#\x01spotify:user:me:rootlist#";
            let mut change = number.to_le_bytes().to_vec();
            change.extend([1, 0, 0, 0, 1, key.len() as u8]);
            change.extend(key);
            change.push(value.len() as u8);
            change.extend(value);
            change
        };
        let (new, old) = (change(9, b"new"), change(5, b"old"));
        let mut log = piece(2, &new[..20]);
        log.extend(piece(4, &new[20..]));
        log.extend(piece(1, &old));
        log.extend(&piece(1, &change(10, b"half written"))[..30]);
        let mut newest = None;
        search_log(&log, &mut newest);
        assert_eq!(newest, Some((9, b"new".to_vec())));
    }
}
