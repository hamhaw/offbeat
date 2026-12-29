// Your own folders for playlists, and the file they're saved in.
//
// Spotify doesn't tell other apps about its folders, so these are ours. They
// only exist on this PC, in %APPDATA%\Offbeat\folders.json.

use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use windows::Data::Json::{IJsonValue, JsonArray, JsonObject, JsonValue};
use windows::core::{HSTRING, Interface, Result, h};

/// The copy we keep of a file that we couldn't read.
const BROKEN: &str = "folders-broken.json";

#[derive(Clone, Debug, PartialEq)]
pub struct Folder {
    pub name: String,
    pub is_open: bool,
    /// Which playlists are in it, by Spotify's own names for them.
    pub uris: Vec<String>,
}

/// Everything we save about how you arranged your playlists.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Saved {
    pub folders: Vec<Folder>,
    /// The playlists that aren't in a folder, in your order. Empty if you never
    /// changed it.
    pub loose: Vec<String>,
}

/// Reads your folders, or gives back nothing if you haven't made any.
pub fn load() -> Saved {
    // Tests shouldn't touch your real folders.
    if cfg!(test) {
        return Saved::default();
    }
    let Some(file) = file() else {
        return Saved::default();
    };
    let folders = match fs::read_to_string(&file) {
        Ok(text) => from_text(&text),
        Err(error) if error.kind() == ErrorKind::NotFound => return Saved::default(),
        Err(error) => Err(error.into()),
    };
    folders.unwrap_or_else(|error| {
        eprintln!("Couldn't read your folders: {error}");
        // Keep a copy, because the next save replaces this file.
        let _ = fs::copy(&file, file.with_file_name(BROKEN));
        Saved::default()
    })
}

pub fn save(saved: &Saved) -> Result<()> {
    if cfg!(test) {
        return Ok(());
    }
    let Some(file) = file() else {
        return Ok(());
    };
    if let Some(home) = file.parent() {
        fs::create_dir_all(home)?;
    }
    // Write a new file first, then swap it in. That way, a crash halfway
    // through can't ruin the old one.
    let new_file = file.with_extension("new");
    fs::write(&new_file, to_text(saved)?)?;
    fs::rename(new_file, file)?;
    Ok(())
}

/// Whether there are any saved folders on this PC.
pub fn are_saved() -> bool {
    file().is_some_and(|file| file.exists())
}

/// Deletes your folders for good. The playlists in them stay in Spotify.
pub fn delete() -> Result<()> {
    if cfg!(test) {
        return Ok(());
    }
    file().map_or(Ok(()), |file| delete_files(&file))
}

fn delete_files(file: &Path) -> Result<()> {
    let others = [file.with_extension("new"), file.with_file_name(BROKEN)];
    for file in others.iter().map(PathBuf::as_path).chain([file]) {
        match fs::remove_file(file) {
            // Not being there is just as good.
            Err(error) if error.kind() != ErrorKind::NotFound => return Err(error.into()),
            _ => {}
        }
    }
    // This only works if it's empty, so it can't take anything else with it.
    if let Some(home) = file.parent() {
        let _ = fs::remove_dir(home);
    }
    Ok(())
}

fn file() -> Option<PathBuf> {
    let home = std::env::var_os("APPDATA")?;
    Some(PathBuf::from(home).join("Offbeat").join("folders.json"))
}

fn to_text(saved: &Saved) -> Result<String> {
    let text = |text: &str| JsonValue::CreateStringValue(&HSTRING::from(text));
    let list = |uris: &[String]| -> Result<JsonArray> {
        let list = JsonArray::new()?;
        for uri in uris {
            list.Append(&text(uri)?.cast::<IJsonValue>()?)?;
        }
        Ok(list)
    };
    let all = JsonArray::new()?;
    for folder in &saved.folders {
        let item = JsonObject::new()?;
        item.SetNamedValue(h!("name"), &text(&folder.name)?)?;
        item.SetNamedValue(h!("open"), &JsonValue::CreateBooleanValue(folder.is_open)?)?;
        item.SetNamedValue(h!("playlists"), &list(&folder.uris)?)?;
        all.Append(&item.cast::<IJsonValue>()?)?;
    }
    let whole = JsonObject::new()?;
    whole.SetNamedValue(h!("folders"), &all)?;
    whole.SetNamedValue(h!("loose"), &list(&saved.loose)?)?;
    Ok(whole.Stringify()?.to_string_lossy())
}

fn from_text(text: &str) -> Result<Saved> {
    let read_list = |list: JsonArray| -> Result<Vec<String>> {
        let mut uris = Vec::new();
        for uri in list {
            uris.push(uri.GetString()?.to_string_lossy());
        }
        Ok(uris)
    };
    let whole = JsonObject::Parse(&HSTRING::from(text))?;
    let mut folders = Vec::new();
    for item in whole.GetNamedArray(h!("folders"))? {
        let item = item.GetObject()?;

        folders.push(Folder {
            name: item.GetNamedString(h!("name"))?.to_string_lossy(),
            is_open: item.GetNamedBoolean(h!("open"))?,
            uris: read_list(item.GetNamedArray(h!("playlists"))?)?,
        });
    }
    // Older files don't have this one.
    let loose = match whole.GetNamedArray(h!("loose")) {
        Ok(list) => read_list(list)?,
        Err(_) => Vec::new(),
    };
    Ok(Saved { folders, loose })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_back_what_it_writes() {
        let folder = |name: &str, is_open, uris: &[&str]| Folder {
            name: name.to_string(),
            is_open,
            uris: uris.iter().map(|uri| uri.to_string()).collect(),
        };
        let folders = [
            folder("Goated \"🔥\" \\ Été", true, &["spotify:playlist:a", "b"]),
            folder("Empty", false, &[]),
        ];
        let saved = Saved {
            folders: folders.to_vec(),
            loose: vec!["c".to_string(), "d".to_string()],
        };
        let text = to_text(&saved).unwrap();
        assert_eq!(from_text(&text).unwrap(), saved);
        assert!(from_text("{\"folders\":[{").is_err());
        // Version 0.1 also saved where a folder was copied from.
        let older = r#"{"folders":[{"name":"Gym","open":true,"spotify":"01","playlists":[]}]}"#;
        let older = from_text(older).unwrap();
        assert!(older.folders[0].name == "Gym" && older.loose.is_empty());
    }

    #[test]
    fn deletes_only_its_own_files() {
        let home = std::env::temp_dir().join(format!("offbeat-test-{}", std::process::id()));
        fs::create_dir_all(&home).unwrap();
        let folders = home.join("folders.json");
        for name in [
            "folders.json",
            "folders.new",
            "folders-broken.json",
            "other.txt",
        ] {
            fs::write(home.join(name), "x").unwrap();
        }
        delete_files(&folders).unwrap();
        let left: Vec<_> = fs::read_dir(&home)
            .unwrap()
            .map(|file| file.unwrap().file_name())
            .collect();
        assert_eq!(left, ["other.txt"]);

        // Once there's nothing else, the place they were in goes too.
        fs::remove_file(home.join("other.txt")).unwrap();
        delete_files(&folders).unwrap();
        assert!(!home.exists());
    }
}
