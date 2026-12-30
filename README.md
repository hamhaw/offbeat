# Offbeat

A small Spotify remote that lives on your Windows 11 taskbar.

**[Download](../../releases/latest)** · [Set up playlists](#set-up-playlists-and-volume) · [Using it](#using-it) · [Privacy](PRIVACY.md)

<img src="docs/bar.png" width="834" alt="Offbeat's bar on the Windows taskbar, next to the clock. It shows the song that's playing, with buttons for previous, pause and next.">

Click the song to open the panel, and the list button to see your playlists:

<p>
  <img src="docs/panel.png" width="49%" alt="Offbeat's panel above the taskbar, with the cover, the volume, the progress line and the buttons.">
  <img src="docs/playlists.png" width="49%" alt="The same panel with the playlists open on its left.">
</p>

- **On the taskbar:** see what's playing, and pause or skip without leaving what you're doing
- **One click away:** the cover, volume, shuffle, repeat and a progress line you can drag
- **Your playlists:** play them, filter them by typing, and sort them into your own folders
- **Light:** it does next to nothing until something changes, and stays out of the way of fullscreen games
- **Private:** no ads, no tracking and no server of mine

The bar works straight away. Playlists and volume need Spotify Premium and a short, one-time setup.

## Install

You need 64-bit Windows 11 and the [Spotify app](https://www.spotify.com/download/windows/).

1. Download the `.msi` file from the [latest release](../../releases/latest).
2. Double-click it and follow the steps. You can choose where Offbeat goes, but pick a folder of your own, as `Program Files` needs admin rights.
3. Leave **Open Offbeat** ticked on the last page. It appears on the taskbar, to the left of the icons by the clock.

**Windows may say it protected your PC.** It does that for apps that haven't paid for a certificate, and this one hasn't. If you downloaded it from this page, click **More info**, then **Run anyway**.

When there's a new version, a round arrow appears next to the button that opens your playlists. Click it, and then click **Update**. Offbeat downloads it, closes for a moment and opens again. Your playlist folders, settings and sign-in stay as they are, and the download is deleted. You can also download the new `.msi` yourself and click through it.

## Set up playlists and volume

The bar and its buttons work straight away. For playlists and the volume, you connect your own Spotify account. It takes about five minutes, once, and **needs Spotify Premium**.

Spotify only lets small apps like this one have five users, so you make your own free "app" on Spotify's site. The page is made for developers and looks technical, but you only fill in one short form.

Click the song on your taskbar, then the list button at the top of the panel, then **Set up**. Offbeat takes you through these steps:

<img src="docs/setup.png" width="864" alt="The four setup steps in Offbeat: open Spotify's page, fill in the form, copy your Client ID, and sign in.">

1. **Open Spotify's page**
   - Click **Open the page**. Log in there and click **Create app**.
2. **Fill in the form**
   - Offbeat has a button for each box. Click it to copy, then paste into the box with the same name.
   - The **Redirect URI** should be `http://127.0.0.1:47821/callback`. Click **Add** if there's a button for it.
   - If it asks which APIs you'll use, tick **Web API**.
   - Accept the terms and click **Save**.
3. **Copy your Client ID**
   - Copy the **Client ID** from your new app's page, then click **Paste ID** in Offbeat.
   - Don't copy the client secret. Offbeat doesn't need it, and you shouldn't give it to anyone.
4. **Sign in**
   - Click **Sign in** and agree on Spotify's page. Your playlists then appear in Offbeat.

### Using a friend's app instead

If a friend already has Offbeat set up, you can skip the form. They open their app on Spotify's site, add your name and Spotify email under **User Management**, and send you their **Client ID**, never the secret. Copy it, click **A friend sent me an ID** in Offbeat, then **Paste ID**. You sign in as yourself, so you each only see your own playlists.

## Using it

| To do this | Do that |
|---|---|
| Open or close the panel | Click the song on the taskbar |
| Jump to another part of the song | Drag the progress line in the panel |
| Change Spotify's volume | Drag the line to the right of the cover, or turn the mouse wheel over it |
| Play a playlist | Double-click it, or click the play button on its row |
| Open what's playing in Spotify | Click **Now playing** at the top. It goes to the playlist, or to the album if the song isn't from one |
| Open the song, artist or album in Spotify | Click its name in the panel |
| Open another playlist in Spotify | Right-click it, then click **Open Spotify** |
| Read a long playlist name | Rest the mouse on it, and it scrolls |
| Find a playlist | Click the filter box and type |
| Make a folder | Click **+** above your playlists, type a name and tick what goes in it |
| Change the order | Drag a playlist or folder |
| Move a playlist to a folder | Drag it there, or right-click it |
| Rename a folder | Right-click it, then click **Rename**. Enter saves the new name |
| Choose what's in a folder, change its order or delete it | Right-click it, then click **Edit playlists** |
| Change the settings or disconnect Spotify | Click the sliders button above your playlists |
| Switch to the solid Classic theme, or back | Tick or untick **Classic theme** in the settings. The usual one, Acrylic, blurs what's behind it |
| Update Offbeat | Click the round arrow at the top, which shows when there's a new version, and then **Update** |
| Look for updates now, or turn that off | Click **Check now**, or untick **Check for updates**, in the settings |
| Quit Offbeat | Click **Quit Offbeat** in the settings, or click Offbeat's icon by the clock and then **Quit** |
| Disconnect without the panel | Click Offbeat's icon by the clock |

Folders are kept on your PC and don't change anything in Spotify. Spotify doesn't share its own folders with other apps, so you make yours here.

## If something's wrong

- **It says nothing is playing:** open the Spotify app on this PC and play a song. Offbeat can't see music that's playing in a browser.
- **I can't find the icon by the clock:** click the small arrow there, as Windows hides new icons.
- **Spotify doesn't accept the address:** click **Redirect URI** in step 2 to copy it, instead of typing it. It has to match exactly.
- **An update didn't work:** you still have the version you had. Try again, or download the `.msi` from the [latest release](../../releases/latest) and click through it.
- **A playlist won't start:** check that you have Premium. If Spotify is closed, Offbeat opens it first, which takes a moment.

## Your privacy

- Offbeat only talks to Spotify, and to GitHub for updates. You can turn off the automatic checks. There are no ads, no tracking, and nothing is sent to me.
- You type your password on Spotify's page, so Offbeat never sees it.
- Your sign-in is kept in Windows Credential Manager, and your folders in `%APPDATA%\Offbeat`. **Disconnect Spotify**, in the settings or the menu of the icon by the clock, deletes your sign-in and lets you choose whether to delete your folders too.

The full [privacy policy](PRIVACY.md) has the details, and there's a short [user agreement](TERMS.md) too.

## Uninstall

First click **Disconnect Spotify**, in the settings or the menu of the icon by the clock, and choose whether to keep your folders. Then go to **Settings > Apps > Installed apps**, find Offbeat and click **Uninstall**. If you kept your folders, they're in `%APPDATA%\Offbeat`, which you can delete.

## Build it yourself

Offbeat is written in [Rust](https://rustup.rs). You also need Microsoft's C++ build tools with the Windows SDK, which Rust's installer offers to get for you.

```powershell
cargo run --release
```

[`src/main.rs`](src/main.rs) says what each file is for. To make the installer, get [WiX 3.14](https://github.com/wixtoolset/wix3/releases) and run:

```powershell
.\installer\build.ps1 -Wix C:\path\to\wix
```

## Licence

Offbeat is free to use, change and share, under the [MIT licence](LICENSE).

---

Offbeat isn't made by Spotify or connected to it. Spotify is a trademark of Spotify AB, and so is its logo, which isn't covered by Offbeat's licence. The album covers in the pictures belong to their owners, and aren't covered by it either. The font is [Geist Mono](https://github.com/vercel/geist-font), under [its own licence](assets/GeistMono-LICENSE.txt).

Thanks to [Aux](https://github.com/ahizechi/Aux), which helped me work out how to put a window on the Windows 11 taskbar.
