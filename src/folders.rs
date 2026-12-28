// Your own folders for playlists, and the file they're saved in.
//
// Spotify doesn't tell other apps about its folders, so these are ours. They
// only exist on this PC, in %APPDATA%\Spotify dash\folders.json.

use std::fs;
use std::io::ErrorKind;
use std::path::PathBuf;

use windows::Data::Json::{IJsonValue, JsonArray, JsonObject, JsonValue};
use windows::core::{HSTRING, Interface, Result, h};

#[derive(Clone, Debug, PartialEq)]
pub struct Folder {
    pub name: String,
    pub is_open: bool,
    /// If it's copied from Spotify, Spotify's own number for it. Otherwise empty.
    pub spotify_id: String,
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
        let _ = fs::copy(&file, file.with_file_name("folders-broken.json"));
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

fn file() -> Option<PathBuf> {
    let home = std::env::var_os("APPDATA")?;
    Some(
        PathBuf::from(home)
            .join("Spotify dash")
            .join("folders.json"),
    )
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
        item.SetNamedValue(h!("spotify"), &text(&folder.spotify_id)?)?;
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
            // Files from before we could copy folders don't have this.
            spotify_id: match item.GetNamedString(h!("spotify")) {
                Ok(id) => id.to_string_lossy(),
                Err(_) => String::new(),
            },
            uris: read_list(item.GetNamedArray(h!("playlists"))?)?,
        });
    }
    // Older files don't have this one either.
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
            spotify_id: "01".to_string(),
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
        let older = r#"{"folders":[{"name":"Gym","open":true,"playlists":[]}]}"#;
        let older = from_text(older).unwrap();
        assert!(older.folders[0].spotify_id.is_empty() && older.loose.is_empty());
    }
}
