# Overtone on Android

Overtone runs on 64-bit ARM phones with Android 8 or later. You can use it with music stored on the phone, or pair it with your computer to browse and play your whole library.

The Android app is a prerelease. A new build is published whenever the app changes, so expect rough edges.

## Install

1. On your phone, open [Overtone's releases](https://github.com/JacksonFergusonDev/overtone/releases) and find the newest one named **Android (build …)**.
2. Download `overtone-aarch64.apk` and open it. Android asks you to allow installs from your browser the first time.
3. Open Overtone.

To update later, open **Settings > App updates** in Overtone and tap **Check for update**, then **Download & install**. The first time, Android asks you to allow installs from Overtone; allow it, go back, and tap **Install update**. Your library and pairing stay.

## Use music on the phone

Under **Settings > Library folders**, add the folder that holds your music, then scan it. Android asks for access to all files, which Overtone needs to read your music where it is.

You can tag vibes, audit tracks, use **Check**, **Quick Double**, and the **Visualizer**, and edit metadata. Syncing to Serato, Rekordbox, and Traktor, exporting to a USB stick, and converting or repairing files need a computer.

Music keeps playing when you switch apps or lock the phone. Swipe Overtone out of Recents to stop it.

## Pair with your computer

Your phone can also play the library on your computer, over your Wi-Fi or [Tailscale](https://tailscale.com). If you'd rather not leave a computer on, [run a home server](home-server.md) and pair with that instead.

1. On your computer, open **Settings > Mobile companion** and choose **Pair a phone**.
2. On your phone, open **Settings > Desktop companion** and tap **Scan QR code**. You can also type the address and 6-digit code your computer shows, then tap **Pair and sync**.

The code works once, for 5 minutes. Your computer has to be on, with Overtone open, for your phone to reach it.

The connection isn't encrypted on its own, so pair on a network you trust, or use the Tailscale address.

## Listen offline

Tracks download when you tap them. To keep whole vibes on the phone, choose them under **Pin Vibes for offline** in **Settings > Desktop companion**, then tap **Download pinned**.

**Audio quality** sets what gets downloaded: the original files, or smaller Opus or AAC copies of them. **Cache limit** sets how much space they can use, from 1 to 8 GB.

## Look through a planned set

Sets you plan from blocks on your computer are under **Sets > Planned** after a sync, also without a connection. See [Look through a set on your phone](blocks.md#look-through-a-set-on-your-phone).

## Send your edits back

Vibes, review decisions, and metadata you change on the phone go back to your computer when you tap **Sync now**. **Pending edits** shows how many are waiting. If your computer has a newer edit to the same thing, it keeps its own and your phone lists the edit it turned down.

## If the phone can't connect

- If your computer's address changed, tap **Reconnect** and scan a new code or type the new address. Your downloads, pins, and unsent edits stay.
- **Unpair** removes the computer's tracks, downloads, and pins from the phone, along with any edits you haven't synced.
- To cut off a lost phone, choose **Revoke** next to its name under **Settings > Mobile companion** on your computer.
