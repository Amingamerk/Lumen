# Lumen user guide

Lumen plays YouTube Music, SoundCloud and Spotify from one library and one queue. This guide covers installing it, connecting your accounts and looking after your data.

## Install

1. Run `Lumen_<version>_x64-setup.exe`. It installs for your Windows user only, so it asks for no administrator rights, into `%LOCALAPPDATA%\Lumen`.
2. **SmartScreen.** Lumen's installer is not code-signed, so Windows may show "Windows protected your PC". Click **More info**, then **Run anyway**.
3. **Smart App Control.** On Windows 11 with Smart App Control turned on, Windows may block an unsigned app outright, with no "Run anyway" button. Smart App Control can only be turned off in Windows Security (App & browser control → Smart App Control), and once off it cannot be turned on again without resetting Windows. Decide for yourself whether that trade is worth it.
4. If WebView2 is missing, the installer downloads it from Microsoft.

If Lumen cannot start, it shows a message box that says why and where its log is.

## Connect your services

Open **Settings → Accounts**. Each service is connected by logging in to its own website in a Lumen window. Lumen keeps the login in Windows Credential Manager, never in a file, and uses no API keys. Before a first connection Lumen says what it means and waits for you to continue.

- **YouTube Music**: click **Sign in** and sign in with your Google account. YouTube Music is where Lumen plays most songs from, including matched Spotify songs.
- **SoundCloud**: click **Connect** and sign in with email, Google, Apple or Facebook. Your SoundCloud likes can be imported into the library.
- **Spotify import**: log in to import your playlists and liked songs. Lumen matches each Spotify song to YouTube Music (and then SoundCloud). Songs it could not match well are listed for review.

Lumen paces its requests to each service, like a person using the website would, and pauses a service for a while if that service asks it to slow down.

## Spotify playback needs a separate free account

Songs that have no YouTube Music or SoundCloud match can play through Spotify's own web player, hidden inside Lumen. Lumen never plays ads: it mutes and skips them. Because that is against Spotify's terms, **use a separate, free Spotify account for playback**, not the account your library comes from. That account may get banned; your main account and library are not touched.

Connect it under **Settings → Accounts → Spotify playback** with **Connect**. Without it, songs with no match are greyed out and skipped.

## Closing the window

Closing Lumen's window keeps it running in the notification area (the tray, by the clock), so the music goes on. Click the Lumen icon there to bring the window back, or right-click it for Play / Pause, Next, Previous and **Quit Lumen**. To have the close button quit Lumen instead, turn off **Keep playing in the tray when the window is closed** in Settings > Playback. While the window is hidden, Lumen asks its page to hold less memory and stops sending it the playing time; both come back when you show the window.

## Backups

Your likes, playlists, imports and play history live in one file, `%LOCALAPPDATA%\dev.lumen.player\library.db`. Lumen copies it to the `backups` folder next to it once a day, before every update of its format, and when you click **Settings → Library backups → Back up now**. The newest 7 copies are kept.

To restore one: close Lumen, open the backups folder (**Open backups folder** in Settings), and copy the backup you want over `library.db` in the folder above. Delete `library.db-wal` and `library.db-shm` there if they exist.

## Logs

When something goes wrong, Lumen writes it to a few small log files. **Settings → About → Open logs folder** shows them. They contain no passwords or cookies. If Lumen ever crashes, a `crash-<time>.txt` is kept there too. Attach these files when you report a problem.

## Disconnect and uninstall

- **Disconnect** (Settings → Accounts, per service) logs Lumen out of that service and removes its login from Credential Manager.
- **Uninstall** Lumen from Windows Settings → Apps. The uninstaller removes the program, and keeps your library and settings in `%LOCALAPPDATA%\dev.lumen.player` unless you tick **Delete the application data**.
- Uninstalling does **not** remove the logins from Credential Manager. Disconnect each service first if you want them gone.
