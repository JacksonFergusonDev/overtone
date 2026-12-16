package com.jacksonferguson.overtone

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.media.AudioAttributes
import android.media.AudioFocusRequest
import android.media.AudioManager
import androidx.core.content.ContextCompat

/**
 * Holds Android's audio focus while Overtone plays, as every music app does:
 * starting playback pauses SoundCloud, Spotify, or Apple Music, and another
 * app starting playback (or a call) pauses Overtone. Unplugging headphones or
 * disconnecting Bluetooth audio pauses too.
 *
 * Playback itself runs in Rust (Oboe), so the page reports when it starts and
 * stops, and this tells the page to pause or resume through [onCommand] with
 * "pause" or "play".
 */
class AudioFocus(context: Context, private val onCommand: (String) -> Unit) {
  private val appContext = context.applicationContext
  private val audioManager = appContext.getSystemService(Context.AUDIO_SERVICE) as AudioManager
  private val lock = Any()

  /** Whether Overtone holds focus, or asked for it and is waiting. */
  private var held = false

  /** Paused for a call or a short sound, so focus returning resumes playback. */
  private var resumeOnGain = false

  /**
   * A "pause" this sent hasn't reached the page yet. Until it does, the page
   * starting playback (such as the next track at the end of one) is not the
   * user's choice and mustn't cancel resuming after the interruption.
   */
  private var pausePending = false
  private var noisyRegistered = false

  private val request: AudioFocusRequest =
    AudioFocusRequest.Builder(AudioManager.AUDIOFOCUS_GAIN)
      .setAudioAttributes(
        AudioAttributes.Builder()
          .setUsage(AudioAttributes.USAGE_MEDIA)
          .setContentType(AudioAttributes.CONTENT_TYPE_MUSIC)
          .build(),
      )
      // Navigation prompts and notifications duck Overtone instead of pausing it.
      .setWillPauseWhenDucked(false)
      // Play pressed during a call waits for the call to end.
      .setAcceptsDelayedFocusGain(true)
      .setOnAudioFocusChangeListener(::onFocusChange)
      .build()

  private val noisyReceiver = object : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
      if (intent.action == AudioManager.ACTION_AUDIO_BECOMING_NOISY) {
        synchronized(lock) { pauseFor(resume = false) }
      }
    }
  }

  /** Called by the page whenever playback starts or stops. */
  fun setPlaying(playing: Boolean) {
    synchronized(lock) {
      if (playing) {
        if (pausePending) return
        resumeOnGain = false
        if (!held) {
          when (audioManager.requestAudioFocus(request)) {
            AudioManager.AUDIOFOCUS_REQUEST_GRANTED -> held = true
            AudioManager.AUDIOFOCUS_REQUEST_DELAYED -> {
              // During a call: wait, and start once Android grants focus.
              held = true
              pauseFor(resume = true)
              return
            }
            else -> {
              pauseFor(resume = false)
              return
            }
          }
        }
        registerNoisy()
      } else {
        pausePending = false
        unregisterNoisy()
        // Keep focus through a call or a short interruption, so Android
        // hands it back and playback resumes.
        if (held && !resumeOnGain) {
          audioManager.abandonAudioFocusRequest(request)
          held = false
        }
      }
    }
  }

  private fun onFocusChange(change: Int) {
    when (change) {
      AudioManager.AUDIOFOCUS_GAIN -> {
        val resume = synchronized(lock) {
          val resume = resumeOnGain
          resumeOnGain = false
          resume
        }
        if (resume) onCommand("play")
      }
      AudioManager.AUDIOFOCUS_LOSS_TRANSIENT -> synchronized(lock) { pauseFor(resume = true) }
      AudioManager.AUDIOFOCUS_LOSS -> synchronized(lock) {
        held = false
        audioManager.abandonAudioFocusRequest(request)
        pauseFor(resume = false)
      }
      // AUDIOFOCUS_LOSS_TRANSIENT_CAN_DUCK: Android lowers the volume itself.
    }
  }

  /** Tells the page to pause. Call holding [lock]. */
  private fun pauseFor(resume: Boolean) {
    resumeOnGain = resume
    pausePending = true
    onCommand("pause")
  }

  private fun registerNoisy() {
    if (noisyRegistered) return
    ContextCompat.registerReceiver(
      appContext,
      noisyReceiver,
      IntentFilter(AudioManager.ACTION_AUDIO_BECOMING_NOISY),
      ContextCompat.RECEIVER_NOT_EXPORTED,
    )
    noisyRegistered = true
  }

  private fun unregisterNoisy() {
    if (!noisyRegistered) return
    try {
      appContext.unregisterReceiver(noisyReceiver)
    } catch (_: IllegalArgumentException) {
      // Already gone.
    }
    noisyRegistered = false
  }
}
