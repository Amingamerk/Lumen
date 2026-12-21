# Homelab Setup Guide

Run `lumen-server` on a Linux homelab host behind Tailscale HTTPS so you can listen to your Lumen library on iPhone with background audio, lockscreen controls, and AirPods support via an OpenSubsonic client (Amperfy or Substreamer).

For architecture details, see [docs/design/homelab-mobile.md](design/homelab-mobile.md).

## Account-Safety Warning

Every rule in [docs/PROJECT.md](PROJECT.md) section 3c applies to `lumen-server`:

- **Strictly one session per service.** Do not run the Windows desktop app and the Linux homelab independently logged into the same YouTube Music, SoundCloud, or Spotify accounts. Running both independently creates concurrent sessions from different clients and IP addresses.
- **Single source of truth.** When the homelab server is active, it owns your single `library.db`, your encrypted `SecretStore`, and all rate-limit gates. Sign out of the standalone Windows desktop app (or stop using it independently) while the homelab holds your sessions.

## 1. Linux Prerequisites

Install the runtime dependencies on your Linux host (x86_64 or arm64):

- **`yt-dlp`** - required for YouTube Music stream resolution. Install a recent upstream release (distro packages are often outdated).
- **`deno`** - required by `yt-dlp` for YouTube signature challenges. The systemd unit sets `DENO_V8_FLAGS=--optimize-for-size,--single-threaded-gc` to keep memory spikes low.
- **`sqlite3`** - required by `lumen-backup.service` for safe online SQLite backups.
- **`ffmpeg`** (optional, recommended) - used as a fallback remux/transcode path when a track only offers WebM/Opus or HLS and an iOS client requests an iOS-compatible progressive stream.
- **`tailscale`** - required for private HTTPS exposure over your tailnet (`tailscale serve`).

Verify the binaries are on `PATH` (for example `/usr/local/bin` or `/usr/bin`):

```bash
yt-dlp --version
deno --version
sqlite3 --version
ffmpeg -version   # optional
tailscale version
```

## 2. Create the Dedicated User and Master Key

`lumen-server` stores service cookies and tokens in an AEAD-encrypted file under `/var/lib/lumen/secrets.enc`. Systemd delivers the master key from `/etc/lumen/master.key` via `LoadCredential=lumen-master-key:/etc/lumen/master.key`, so the `lumen` user never needs direct read permissions on `/etc/lumen`.

Create the system user and directories:

```bash
sudo useradd --system --no-create-home --shell /usr/sbin/nologin lumen
sudo install -d -o lumen -g lumen -m 0750 /var/lib/lumen /var/cache/lumen
```

Generate a 32-byte random master key owned by `root` with `0600` permissions:

```bash
sudo install -d -o root -g root -m 0700 /etc/lumen
sudo sh -c 'umask 077 && openssl rand 32 > /etc/lumen/master.key'
sudo chown root:root /etc/lumen/master.key
sudo chmod 0600 /etc/lumen/master.key
```

> Keep an offline copy of `/etc/lumen/master.key` (for example in a password manager). Without it, `/var/lib/lumen/secrets.enc` cannot be decrypted after a host rebuild.

## 3. Install the Binary and Systemd Units

Install the compiled `lumen-server` binary to `/usr/local/bin/lumen-server`:

```bash
sudo install -m 0755 ./lumen-server /usr/local/bin/lumen-server
```

Copy the systemd unit files from `deploy/homelab/` and enable both the server and the daily backup timer:

```bash
sudo install -m 0644 deploy/homelab/lumen-server.service /etc/systemd/system/
sudo install -m 0644 deploy/homelab/lumen-backup.service /etc/systemd/system/
sudo install -m 0644 deploy/homelab/lumen-backup.timer /etc/systemd/system/

sudo systemctl daemon-reload
sudo systemctl enable --now lumen-server.service
sudo systemctl enable --now lumen-backup.timer
```

Check that the service started cleanly and is listening only on loopback (`127.0.0.1:4533`):

```bash
sudo systemctl status lumen-server.service
journalctl -u lumen-server.service -n 50 --no-pager
curl -fsS http://127.0.0.1:4533/api/health
```

If you are upgrading and the log says it found `lumen.db` but no `library.db`, stop the service first, since systemd keeps restarting it until this is done. In `/var/lib/lumen`, move away any `library.db-wal` or `library.db-shm` (SQLite would apply them to the renamed file), then rename `lumen.db` to `library.db`, together with its `-wal` and `-shm` files if present.

## 4. Expose Privately with Tailscale Serve

`lumen-server` binds strictly to `127.0.0.1:4533`. Do not bind it to `0.0.0.0`, do not forward router ports, and do not enable Tailscale Funnel (which exposes services to the public internet).

Expose it privately to your tailnet over automatic Tailscale HTTPS:

```bash
sudo tailscale serve --bg http://127.0.0.1:4533
tailscale serve status
```

Your server is now reachable from your own tailnet devices at:

```text
https://<hostname>.<tailnet>.ts.net
```

## 5. Automated Backups and Restore

`lumen-backup.timer` triggers `lumen-backup.service` once per day with up to 1 hour of randomized delay (`Persistent=true` catches up after downtime). The service runs SQLite's online `.backup` command against `/var/lib/lumen/library.db`, writes timestamped snapshots to `/var/lib/lumen/backups/library-YYYYMMDD-HHMMSS.db`, and keeps the newest 14 backups (`LUMEN_BACKUP_RETENTION=14`).

Test a backup run manually and verify the timer schedule:

```bash
sudo systemctl start lumen-backup.service
ls -lh /var/lib/lumen/backups/
systemctl list-timers lumen-backup.timer
```

To restore from a backup snapshot:

```bash
sudo systemctl stop lumen-server.service
sudo cp /var/lib/lumen/backups/library-YYYYMMDD-HHMMSS.db /var/lib/lumen/library.db
sudo rm -f /var/lib/lumen/library.db-wal /var/lib/lumen/library.db-shm
sudo chown lumen:lumen /var/lib/lumen/library.db
sudo chmod 0600 /var/lib/lumen/library.db
sudo systemctl start lumen-server.service
```

## 6. Connect Amperfy or Substreamer on iOS

1. Install **Tailscale** on your iPhone and connect to the same tailnet as your homelab host.
2. Install **Amperfy** or **Substreamer** from the iOS App Store.
3. Add a new OpenSubsonic / Subsonic server in the app:
   - **Server URL:** `https://<hostname>.<tailnet>.ts.net`
   - **Username / Password:** the local OpenSubsonic credential you configured on `lumen-server`
4. Verify playback with the screen locked and over cellular data. Native `AVPlayer` handles background playback, track-to-track transitions, lockscreen metadata, and AirPods controls.
5. For Lumen-specific management (importing or refreshing service cookies, starting hybrid Radio playlists, reviewing Spotify matches, and triggering library updates), open `https://<hostname>.<tailnet>.ts.net/` in Safari or Firefox on your iPhone.
