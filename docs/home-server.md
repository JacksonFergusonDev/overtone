# Run Overtone on a home server

`overtone-server` keeps your music library on a machine that stays on, such as a Raspberry Pi or a mini PC, and serves it to the Overtone app on your Android phone. Your phone can browse the library, stream tracks, and download Vibes for offline use while your Mac is asleep. It does the same job as the **Mobile companion** in the desktop app, without a Mac.

The server reads your music and never changes it. It does not modify, move, rename, or delete audio files. It writes only to its own data folder, which must be separate from your music.

This page covers pairing a phone and securing the connection. Installing and running the server as a service comes with the packages.

## Before you start

- A Linux machine running Debian 13 or Raspberry Pi OS based on it, with a folder of music on it.
- `ffmpeg` 6 or newer (`sudo apt install ffmpeg`). Without it the server still runs, but compact AAC streaming is off.
- A data folder for the server, such as `/var/lib/overtone`. Never use your music folder or a folder inside it. The server refuses to start if you do.

## Start the server

```bash
overtone-server run --state-dir /var/lib/overtone --music /srv/music
```

It scans your music folder, then analyzes new tracks for quality, waveform, loudness, and key. It repeats every 10 minutes, and `kill -HUP` on the process starts a scan at once. Files that were modified in the last 30 seconds wait for the next scan, so a copy that is still running is not read half finished.

Add music by copying files into the music folder over SMB, SFTP, or rsync. Do not rename or move files after they are scanned: a moved file looks like a new track, and the old one is flagged missing with its Vibes still attached. Never run `rsync --delete` into the music folder.

## Pair a phone

On the server, in a second terminal:

```bash
overtone-server pair --state-dir /var/lib/overtone --public-url https://pi.example.ts.net
```

It prints a QR code, the address, and a 6-digit code. In Overtone on your phone, open **Settings > Desktop companion** and tap **Scan QR code**, or type the address and code. The code works once and expires after 5 minutes. After five wrong guesses it stops working, and you run `pair` again for a new one.

`--public-url` is the address your phone uses to reach the server. Give it more than once to list several, tried in order. If the server listens on a network address (see below) you can leave it out, and the server's own address is used. A server that listens on loopback only has no address a phone can use, so `pair` asks for `--public-url`.

## See and remove paired phones

```bash
overtone-server devices list --state-dir /var/lib/overtone
overtone-server devices revoke --state-dir /var/lib/overtone "Pixel 9"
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

1. On the server, run `overtone-server pair`. Enter the address and code (or paste the pairing link) in Overtone, and choose a folder for the mirror. Pick a folder of its own, not your main library. If it is on an external disk, format the disk as APFS: on exFAT, names with accents can show up twice in Overtone.
2. Choose what to mirror: the Vibes you pick, or everything on the server. Click **Check the server** to see how many tracks and how many gigabytes that is, and whether it fits.
3. Click **Mirror now**. Each file is downloaded, checked against the server's audio, and added to your library. A track you already have is linked, not downloaded again.

Overtone only adds files to the mirror folder. It never deletes, replaces, or moves one. A track the server removes stays on your Mac and is listed under **Removed from the server**. If the server's audio for a track changes, the new audio arrives as a new file and the old one is listed under **Replaced on the server**, for you to decide about.

If the server moves a file to another folder, Overtone sees it as a new track with the same audio. It does not download it again: your copy stays where it is, keeps its place in your crates, and is linked to the track's new place on the server. The track loses its Vibes on the server when it moves. Your Mac's copy keeps them.

If you rename a Vibe you chose, on the server or on your Mac, Overtone follows it and keeps mirroring it. If the server no longer has a Vibe you chose (it was deleted there), the card says so ("Dubs is no longer on the server, so nothing is mirrored for it.") and the pass says so too, and the tracks you already have stay. Untick the Vibe to stop choosing it. Overtone learns a Vibe's identity the next time you click **Check the server** or **Mirror now** after you choose it, so click one of them once after choosing.

A pass stops early, and tells you why, when going on would not help: the server doesn't answer, it no longer accepts this Mac, or the mirror folder is gone (an unplugged disk). Files that finished stay, and the next pass picks up the rest.

If the server gets a new address, or was reset, or its pairing with this Mac was revoked, click **Reconnect**. Enter the new address, and a new pairing code (or paste the pairing link) if the server asks for one. Your folder, Vibe choices, mirrored files, and edits you haven't sent all stay. You don't need **Stop mirroring** for this.

While a Mac mirrors a server, it stops hosting for phones. Pair your phone with the server instead. Edits you make to a mirrored track (Vibes, metadata, reviews) go to the server on the next mirror pass. Edits made on the server after a track is first mirrored do not come to your Mac yet. The card shows how many edits wait to be sent, and lists any the server didn't take because it had a newer one. Edits you make with `overtone-cli` are not sent, and deleting a Vibe on your Mac leaves it on the server.

To end it for good, click **Stop mirroring**. Your files and tracks stay. Then run `overtone-server devices revoke "Mac mirror"` on the server, so the Mac's old pairing stops working.

## What is not tested

The server has been run in a Debian 13 container, but not yet on a Raspberry Pi, with a real tailnet, or with the Android app on a phone. The checks for those are in the manual verification list.
