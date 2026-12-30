# Offbeat's privacy policy

*30 December 2026*

**In short:** Offbeat has no server. Your information stays on your PC. Offbeat only talks to Spotify, and to GitHub to look for updates and download them. I can't see any of it.

This policy covers everything Offbeat does with your information. hamhaw makes Offbeat and is responsible for it. Spotify isn't.

## Without connecting your account

Windows tells Offbeat which song Spotify is playing, along with its cover and how far along it is. Offbeat shows that and sends it nowhere. It also looks for updates, as described below.

## If you connect your Spotify account

Spotify asks you first, and then Offbeat can get:

| What | Why |
|---|---|
| Your playlists, including private ones: their names, covers and Spotify's IDs for them | To show them and play the one you pick |
| What's playing, and from which album or playlist | To mark that playlist and open the right page in Spotify |
| The devices you have Spotify open on, and their volume | To find Spotify on this PC and change its volume |

Offbeat also tells Spotify what to play and how loud, when you ask it to.

You type your password on Spotify's own page. Offbeat never sees it, and doesn't ask for your email address.

## What's kept on your PC

| What | Where | Until |
|---|---|---|
| Your sign-in: a key from Spotify, and the Client ID of your Spotify app | Windows Credential Manager | You disconnect |
| Your folders: their names, and Spotify's IDs for your playlists and their order | `%APPDATA%\Offbeat` | You delete them |
| Your settings: whether the playlists were open, which theme you use, whether Offbeat starts with Windows and checks for updates, and where you installed it | The Windows registry | You change or remove them |

Playlist names, covers and what you've played are only kept in memory, and are gone when you quit Offbeat.

Offbeat only reads your clipboard when you paste something: with **Paste ID**, or with Ctrl+V in a text box. What you paste in a text box stays on your computer. With **Paste ID**, if what you copied has the shape of a Client ID, it checks that with Spotify. Otherwise it ignores it.

## Updates

When it starts, and once a day while it's open, Offbeat asks GitHub, where I share it, what the newest version is. It also asks when you click **Check now**. GitHub can see your internet address then, like any website you visit, and that Offbeat is asking. Offbeat doesn't send your name, your Spotify account or anything about your music. You can turn off the automatic checks with **Check for updates** in the settings.

Nothing is downloaded or installed until you click **Update**. Offbeat then downloads the installer from GitHub, checks that it's the right file, installs it and opens again. It keeps the installer and a copy of itself in Windows' folder for temporary files while it does that, and deletes both afterwards. Your sign-in, folders and settings stay as they are, and updating doesn't send them anywhere.

**What's new** and **Privacy policy** open a page on GitHub in your own browser.

## Who gets it

- **Spotify**, as Offbeat asks it for the things above. What Spotify does with that is in [Spotify's privacy policy](https://www.spotify.com/legal/privacy-policy/).
- **GitHub**, as described under Updates. [GitHub's privacy statement](https://docs.github.com/site-policy/privacy-policies/github-privacy-statement) says what it does with that. It also covers downloading Offbeat and opening an issue there.
- **Nobody else.** There are no ads, no tracking and no statistics, and nothing is sent to me or sold.

## Cookies

Offbeat doesn't use cookies, and doesn't let anyone else place them. When you connect, Spotify's page opens in your own browser and may use its own. You can manage those in your browser's settings.

## Disconnecting and deleting

1. Click the sliders button above your playlists and choose **Disconnect Spotify**, or do that from Offbeat's icon by the clock. This deletes your sign-in straight away, and Offbeat stops asking Spotify for anything.
2. Choose whether to delete your folders too. If you keep them, only the file on your PC stays, so that they're there if you connect again.
3. To take back the permission on Spotify's side too, remove your app on [Spotify's apps page](https://www.spotify.com/account/apps/).

I don't have any of your information, so there's nothing for me to look up, correct or delete. All of it is on your PC, where you can do that yourself.

## Children

Offbeat isn't meant for children.

## Changes and questions

If this policy changes, the new version goes on this page with a new date. Updating inside Offbeat doesn't show it to you again, so if something important changes, the notes under **What's new** say so before you update. For questions about your information, open an issue on [Offbeat's GitHub page](https://github.com/hamhaw/offbeat/issues). Issues are public, so please don't put anything private in one.
