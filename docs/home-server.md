# Run Overtone on a home server

`overtone-server` keeps your music library on a machine that stays on, such as a Raspberry Pi or a mini PC, and serves it to the [Overtone app on your Android phone](android.md). Your phone can browse the library, stream tracks, and download Vibes for offline use while your Mac is asleep. It does the same job as the **Mobile companion** in the desktop app, without a Mac.

The server reads your music and never changes it. It does not modify, move, rename, or delete audio files. It writes only to its own data folder, which must be separate from your music.

This page covers installing the server, pairing a phone, securing the connection, and mirroring the server onto your Mac.

## Before you start

- A Linux machine running Debian 13 or Raspberry Pi OS based on it (or Ubuntu 24.04 or newer), 64-bit, on a Raspberry Pi 4 or 5, a mini PC, or similar. Use at least 4 GB of memory.
- A folder of music on it. The server reads it and never changes it.
- `ffmpeg` 9 or newer on `PATH`, or pointed to by `OVERTONE_FFMPEG` in `/etc/overtone-server.env`. Debian 13 and Ubuntu 24.04 ship older versions in `apt`, so use a newer static build rather than `apt install ffmpeg`. Without it the server still runs, but compact AAC streaming and decoding some files are off.
- A data folder for the server. The steps below use `/var/lib/overtone-server`. It must not be your music folder or a folder inside it. The server refuses to start if it is.

## Install

Each release has an archive for each of `x86_64` and `aarch64` (a Raspberry Pi 4 or 5 with 64-bit Raspberry Pi OS is `aarch64`): `overtone-server-<version>-<architecture>-unknown-linux-gnu.tar.gz`, with a `.sha256` file to check it. Download both, then:

```bash
sha256sum --check overtone-server-*.tar.gz.sha256
mkdir overtone-server && tar xzf overtone-server-*.tar.gz -C overtone-server
cd overtone-server
sudo install -m 0755 overtone-server /usr/local/bin/overtone-server
sudo useradd --system --home-dir /var/lib/overtone-server --shell /usr/sbin/nologin overtone
sudo install -m 0644 overtone-server.env.example /etc/overtone-server.env
sudo install -m 0644 overtone-server.service /etc/systemd/system/overtone-server.service
```

Edit `/etc/overtone-server.env` and set `OVERTONE_SERVER_MUSIC` to your music folder. The file lists the other settings. Then:

```bash
sudo systemctl daemon-reload
sudo systemctl enable --now overtone-server
journalctl -u overtone-server -f
```

The log shows the first scan and the analysis of each new track. A first scan reads every file once, so it takes as long as copying your library takes. The analysis of a large library takes hours on a Raspberry Pi. You can pair a phone while it runs.

The service runs as its own user, can write only to `/var/lib/overtone-server`, and sees the rest of the disk as read only. Your music is readable by it, so the `overtone` user needs permission to read the folder (for example, make it readable by everyone, or add `overtone` to the group that owns it). The log names files it can't read. Once you fix the permissions, the next scan picks them up.

To run it by hand instead of as a service: `overtone-server run --state-dir /var/lib/overtone-server --music /srv/music`.

A Raspberry Pi has no clock that runs while it is off, and the server uses the time to decide which of two edits was made last. So that it waits for the right time when it starts, run `sudo systemctl enable systemd-time-wait-sync`. The server then also waits for the network, because that is where the time comes from.

## Add music

Copy files into the music folder over SMB, SFTP, or rsync. The server notices new files at its next scan (every 10 minutes by default). `sudo systemctl reload overtone-server` scans at once, also while new tracks are still being analyzed: the analysis pauses after the track it is on and goes on after the scan. Files that were modified in the last 30 seconds wait for the next scan, so a copy that is still running is not read half finished.

- Do not rename or move files after they are scanned. A moved file looks like a new track, and the old one is flagged missing with its Vibes still attached.
- If you take a folder out of `OVERTONE_SERVER_MUSIC` and restart the server, its tracks are flagged missing. They keep their Vibes and reviews, and come back if you add the folder again.
- Never run `rsync --delete` into the music folder, and don't clean it up from the server's side while the server runs. Overtone never deletes your files, but another program can.
- If your music is on a disk of its own, it can be unplugged: while the music folder is empty, the server leaves its tracks alone and says so in the log. If the disk is mounted on a folder inside the music folder, its tracks are flagged missing until it is back. Nothing is lost either way.
- Raise the scan interval, or turn scans off (`OVERTONE_SERVER_SCAN_MINUTES=0`) and reload when you add music, if scanning a very large folder on a slow disk is too much work to repeat every 10 minutes.

## Upgrade and back up

To upgrade, stop the service, install the new binary, and start it again. If the new version changes the library's format, the server first keeps a copy of the old library in `/var/lib/overtone-server/library.sqlite.backups/`, because a binary cannot go back to an older format afterwards. If there is no room for the copy, the server does not start and leaves the library as it was. Start the new version once before you use `pair` or `devices`.

Back up `/var/lib/overtone-server/library.sqlite` (your Vibes, reviews, and analysis; the server can rebuild the analysis but not your Vibes) with the service stopped, or with `sqlite3 library.sqlite ".backup copy.sqlite"`. If you restore an older copy over the current one, the server notices when it starts and tells phones to download the full catalog again once.

## Pair a phone

On the server, in a second terminal (run it as the `overtone` user, so it can read the server's data):

```bash
sudo -u overtone overtone-server pair --state-dir /var/lib/overtone-server --public-url https://pi.example.ts.net
```

It prints a QR code, the address, and a 6-digit code. In Overtone on your phone, open **Settings > Desktop companion** and tap **Scan QR code**, or type the address and code. The code works once and expires after 5 minutes. After five wrong guesses it stops working, and you run `pair` again for a new one.

`--public-url` is the address your phone uses to reach the server. Give it more than once to list several, tried in order. If the server listens on a network address (see below), you can leave it out: `pair` uses the address the server last started on. A server that listens on loopback only has no address a phone can use, so `pair` asks for `--public-url`.

## See and remove paired phones

```bash
sudo -u overtone overtone-server devices list --state-dir /var/lib/overtone-server
sudo -u overtone overtone-server devices revoke --state-dir /var/lib/overtone-server "Pixel 9"
```

Revoking works by device ID, or by name when only one active phone has it. The phone stops working at once. It can pair again with a new code.

## Keep the connection private

The server listens on `127.0.0.1:4242` by default, which only the server itself can reach. The pairing code, the access token, and your music all travel over this connection, so the safest setup puts [Tailscale](https://tailscale.com) in front of it:

1. Install Tailscale on the server and on your phone, and sign in to the same tailnet.
2. In the Tailscale admin console, turn on **MagicDNS** and **HTTPS Certificates**.
3. On the server, run `sudo tailscale serve --bg 4242`. It prints an address such as `https://pi.example.ts.net`.
4. Use that address as `--public-url` when you pair.

Tailscale handles the certificate and renews it. The server itself never sees an unencrypted connection from outside the machine.

**The machine name is public.** The name in `https://<machine>.<tailnet>.ts.net` is published in certificate transparency logs when Tailscale gets the certificate. Give the server a neutral name that does not include your own name.

If you would rather not use HTTPS, listen on the server's Tailscale address, for example `--bind 100.101.102.103:4242`. Tailscale encrypts that traffic between your devices. Listening on `0.0.0.0` makes the server reachable on your whole network without encryption, and the server logs a warning when you do.

## Mirror the server onto your Mac

If you use Serato, Rekordbox, or Traktor, your DJ software needs real files at stable paths. In **Settings > Home server mirror** on your Mac:

1. On the server, run `overtone-server pair` as shown under [Pair a phone](#pair-a-phone). Enter the address and code (or paste the pairing link) in Overtone, and choose a folder for the mirror. Pick a folder of its own, not your main library. If it is on an external disk, format the disk as APFS: on exFAT, names with accents can show up twice in Overtone.
2. Choose what to mirror: the Vibes you pick, or everything on the server. Click **Check the server** to see how many tracks and how many gigabytes that is, and whether it fits.
3. Click **Mirror now**. Each file is downloaded, checked against the server's audio, and added to your library. A track you already have is linked, not downloaded again.

Overtone only adds files to the mirror folder. It never deletes, replaces, or moves one. A track the server removes stays on your Mac and is listed under **Removed from the server**. If the server's audio for a track changes, the new audio arrives as a new file (or is linked, if your Mac already has it) and the old one is listed under **Replaced on the server**, for you to decide about.

If the server moves a file to another folder, Overtone sees it as a new track with the same audio. It does not download it again: your copy stays where it is, keeps its place in your crates, and is linked to the track's new place on the server. The track loses its Vibes on the server when it moves. Your Mac's copy keeps them.

If you rename a Vibe you chose, on the server or on your Mac, Overtone follows it and keeps mirroring it. If the server no longer has a Vibe you chose (it was deleted there), the card says so ("Dubs is no longer on the server, so nothing is mirrored for it.") and the pass says so too, and the tracks you already have stay. Untick the Vibe to stop choosing it. Overtone learns a Vibe's identity the next time you click **Check the server** or **Mirror now** after you choose it, so click one of them once after choosing.

A pass stops early, and tells you why, when going on would not help: the server doesn't answer, it no longer accepts this Mac, or the mirror folder is gone (an unplugged disk). Files that finished stay, and the next pass picks up the rest.

If the server gets a new address, or was reset, or its pairing with this Mac was revoked, click **Reconnect**. Enter the new address, and a new pairing code (or paste the pairing link) if the server asks for one. Your folder, Vibe choices, mirrored files, and edits you haven't sent all stay. You don't need **Stop mirroring** for this.

While a Mac mirrors a server, it stops hosting for phones. Pair your phone with the server instead. Edits you make to a mirrored track (Vibes, metadata, reviews), in the app or with `overtone-cli`, go to the server on the next mirror pass. Edits made on the server after a track is first mirrored do not come to your Mac yet. The card shows how many edits wait to be sent, and lists any the server didn't take because it had a newer one. Deleting a Vibe on your Mac leaves it on the server.

To end it for good, click **Stop mirroring**. Your files and tracks stay. Then revoke `"Mac mirror"` on the server as shown under [See and remove paired phones](#see-and-remove-paired-phones), so the Mac's old pairing stops working.

## What is not tested

The server has been built and run in a Debian 13 container, as the service described here under systemd: installing, starting, reloading, stopping, pairing, and upgrading. It has not yet been run on a Raspberry Pi, with a real tailnet, or with the Android app on a phone, and no speed or memory figure for a Pi has been measured. The checks for those are in the manual verification list.
