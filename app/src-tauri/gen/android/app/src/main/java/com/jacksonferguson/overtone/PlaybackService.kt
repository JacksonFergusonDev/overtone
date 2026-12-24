package com.jacksonferguson.overtone

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.drawable.Icon
import android.media.MediaMetadata
import android.media.session.MediaSession
import android.media.session.PlaybackState
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import android.os.PowerManager
import android.util.Log
import androidx.core.content.ContextCompat

/** Android's media card and foreground lifetime for the Rust audio engine. */
class PlaybackService : Service() {
  private lateinit var session: MediaSession
  private lateinit var notifications: NotificationManager
  private lateinit var focus: AudioFocus
  private lateinit var openApp: PendingIntent
  private lateinit var wakeLock: PowerManager.WakeLock
  private val handler = Handler(Looper.getMainLooper())
  private val demote = Runnable { stopForeground(STOP_FOREGROUND_DETACH) }
  private val expire = Runnable { stopSelf() }
  private val releaseFocus = Runnable { focus.setPlaying(false) }
  private var artworkPath: String? = null
  private var artwork: Bitmap? = null
  private var lastUpdate: PlaybackUpdate? = null

  override fun onCreate() {
    super.onCreate()
    instance = this
    notifications = getSystemService(NotificationManager::class.java)
    notifications.createNotificationChannel(
      NotificationChannel(CHANNEL_ID, "Playback", NotificationManager.IMPORTANCE_LOW),
    )
    openApp = PendingIntent.getActivity(
      this, 0, Intent(this, MainActivity::class.java).setAction(Intent.ACTION_MAIN),
      PendingIntent.FLAG_IMMUTABLE,
    )
    session = MediaSession(this, "Overtone").apply {
      setSessionActivity(openApp)
      setCallback(object : MediaSession.Callback() {
        override fun onPlay() = command("play")
        override fun onPause() = command("pause")
        override fun onSkipToNext() = command("next_track")
        override fun onSkipToPrevious() = command("previous_track")
        override fun onSeekTo(pos: Long) = command("seek", pos)
        override fun onStop() = command("pause")
      }, handler)
    }
    focus = AudioFocus(this) { command(it) }
    wakeLock = getSystemService(PowerManager::class.java)
      .newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "$packageName:playback")
  }

  override fun onBind(intent: Intent?): IBinder? = null

  override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
    val action = intent?.action
    if (action == ACTION_DISMISS) {
      if (lastUpdate?.playing != true) stopSelf()
    } else if (action != null) {
      command(action)
    } else {
      // Meet the foreground-service deadline even if pause or end arrived
      // between the start request and this callback.
      val first = starting
      starting = null
      if (first != null) {
        startForeground(NOTIFICATION_ID, notification(latest ?: first))
        update(latest)
      } else if (lastUpdate == null) {
        stopSelf()
      }
    }
    return START_NOT_STICKY
  }

  private fun update(state: PlaybackUpdate?) {
    handler.removeCallbacks(demote)
    handler.removeCallbacks(expire)
    handler.removeCallbacks(releaseFocus)
    val wasPlaying = lastUpdate?.playing
    lastUpdate = state
    if (state == null) {
      session.setPlaybackState(null)
      session.setMetadata(null)
      session.isActive = false
      handler.postDelayed(releaseFocus, 300L)
      if (wakeLock.isHeld) wakeLock.release()
      // The library can be between tracks. Keep its foreground slot briefly
      // so autoplay can start the next track while Android is locked.
      handler.postDelayed(expire, TRACK_TRANSITION_MS)
      return
    }

    if (artworkPath != state.artwork) {
      artworkPath = state.artwork
      artwork = state.artwork?.let { path ->
        val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
        BitmapFactory.decodeFile(path, bounds)
        val sample = (maxOf(bounds.outWidth, bounds.outHeight) / 600).coerceAtLeast(1)
        BitmapFactory.decodeFile(path, BitmapFactory.Options().apply { inSampleSize = sample })
      }
    }
    session.setMetadata(MediaMetadata.Builder().apply {
      putString(MediaMetadata.METADATA_KEY_TITLE, state.title)
      putString(MediaMetadata.METADATA_KEY_ARTIST, state.artist)
      putString(MediaMetadata.METADATA_KEY_ALBUM, state.album)
      putLong(MediaMetadata.METADATA_KEY_DURATION, state.durationSec.toMillis())
      artwork?.let { putBitmap(MediaMetadata.METADATA_KEY_ALBUM_ART, it) }
    }.build())

    var actions = PlaybackState.ACTION_PLAY or PlaybackState.ACTION_PAUSE or
      PlaybackState.ACTION_PLAY_PAUSE or PlaybackState.ACTION_STOP
    if (state.durationSec > 0.0) actions = actions or PlaybackState.ACTION_SEEK_TO
    if (state.canSkip) {
      actions = actions or PlaybackState.ACTION_SKIP_TO_NEXT or PlaybackState.ACTION_SKIP_TO_PREVIOUS
    }
    session.setPlaybackState(PlaybackState.Builder()
      .setActions(actions)
      .setState(
        if (state.playing) PlaybackState.STATE_PLAYING else PlaybackState.STATE_PAUSED,
        state.elapsedSec.toMillis(),
        if (state.playing) 1f else 0f,
      )
      .build())
    session.isActive = true

    if (state.playing) {
      try {
        startForeground(NOTIFICATION_ID, notification(state))
      } catch (ex: IllegalStateException) {
        Log.w(TAG, "Android denied foreground playback", ex)
        command("pause")
        return
      }
      if (!wakeLock.isHeld) wakeLock.acquire()
    } else {
      if (wakeLock.isHeld) wakeLock.release()
      notifications.notify(NOTIFICATION_ID, notification(state))
      // Keep the paused card available for quick resume and release the
      // foreground slot after the grace period. A call keeps the slot:
      // Android 12+ wouldn't give it back in the background when the call
      // ends, and playback couldn't resume. `expire` still ends the wait.
      if (!focus.awaitingFocus) handler.postDelayed(demote, TRACK_TRANSITION_MS)
      handler.postDelayed(expire, PAUSED_TIMEOUT_MS)
    }
    // Android 15+ permits focus requests from the foreground service.
    if (wasPlaying != state.playing) focus.setPlaying(state.playing)
  }

  private fun notification(state: PlaybackUpdate): Notification {
    val builder = Notification.Builder(this, CHANNEL_ID)
      .setSmallIcon(android.R.drawable.ic_media_play)
      .setContentTitle(state.title)
      .setContentText(state.artist)
      .setLargeIcon(artwork)
      .setContentIntent(openApp)
      .setDeleteIntent(serviceIntent(ACTION_DISMISS))
      .setVisibility(Notification.VISIBILITY_PUBLIC)
      .setOnlyAlertOnce(true)

    // Android 13+ derives its buttons from PlaybackState. These actions
    // also provide the controls on older releases.
    val transport = if (state.playing) {
      action(android.R.drawable.ic_media_pause, "Pause", ACTION_PAUSE)
    } else {
      action(android.R.drawable.ic_media_play, "Play", ACTION_PLAY)
    }
    val style = Notification.MediaStyle().setMediaSession(session.sessionToken)
    if (state.canSkip) {
      builder.addAction(action(android.R.drawable.ic_media_previous, "Previous", ACTION_PREVIOUS))
      builder.addAction(transport)
      builder.addAction(action(android.R.drawable.ic_media_next, "Next", ACTION_NEXT))
      style.setShowActionsInCompactView(0, 1, 2)
    } else {
      builder.addAction(transport)
      style.setShowActionsInCompactView(0)
    }
    return builder.setStyle(style).build()
  }

  private fun action(icon: Int, title: String, action: String): Notification.Action =
    Notification.Action.Builder(Icon.createWithResource("android", icon), title, serviceIntent(action))
      .build()

  private fun serviceIntent(action: String): PendingIntent =
    PendingIntent.getService(
      this, 0, Intent(this, PlaybackService::class.java).setAction(action),
      PendingIntent.FLAG_IMMUTABLE,
    )

  private fun command(kind: String, positionMs: Long? = null) {
    if (lastUpdate != null) onCommand?.invoke(kind, positionMs)
  }

  override fun onDestroy() {
    handler.removeCallbacksAndMessages(null)
    if (wakeLock.isHeld) wakeLock.release()
    focus.release()
    session.release()
    notifications.cancel(NOTIFICATION_ID)
    instance = null
    super.onDestroy()
  }

  companion object {
    private const val TAG = "OvertonePlayback"
    private const val CHANNEL_ID = "playback"
    private const val NOTIFICATION_ID = 1
    private const val TRACK_TRANSITION_MS = 10_000L
    private const val PAUSED_TIMEOUT_MS = 5 * 60_000L
    private const val ACTION_DISMISS = "dismiss"
    private const val ACTION_PLAY = "play"
    private const val ACTION_PAUSE = "pause"
    private const val ACTION_PREVIOUS = "previous_track"
    private const val ACTION_NEXT = "next_track"

    // All access is on Android's main thread. Retain the first playing
    // snapshot until Android starts the service, and coalesce later updates.
    private var instance: PlaybackService? = null
    private var starting: PlaybackUpdate? = null
    private var latest: PlaybackUpdate? = null
    var onCommand: ((String, Long?) -> Unit)? = null

    fun publish(context: Context, state: PlaybackUpdate?) {
      latest = state
      if (starting != null) return
      instance?.let {
        it.update(state)
        return
      }
      if (state?.playing != true) return
      starting = state
      try {
        ContextCompat.startForegroundService(context, Intent(context, PlaybackService::class.java))
      } catch (ex: IllegalStateException) {
        starting = null
        Log.w(TAG, "Android denied foreground playback", ex)
      }
    }

    private fun Double.toMillis(): Long = (this * 1000).toLong()
  }
}
