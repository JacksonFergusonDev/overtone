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
 * The playback service reports the Rust engine's transport here and sends
 * focus-driven play and pause commands through its media session channel.
 * All access is on the main thread.
 */
class AudioFocus(context: Context, private val onCommand: (String) -> Unit) {
  private val appContext = context.applicationContext
  private val audioManager = appContext.getSystemService(Context.AUDIO_SERVICE) as AudioManager

  /** Whether Overtone holds focus, or asked for it and is waiting. */
  private var held = false

  /** Paused for a call or a short sound, so focus returning resumes playback. */
  private var resumeOnGain = false

  /** Whether playback resumes by itself once a call or a short sound ends. */
  val awaitingFocus: Boolean
    get() = resumeOnGain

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
        pauseFor(resume = false)
      }
    }
  }

  /** Called by the service when playback starts or stops. */
  fun setPlaying(playing: Boolean) {
    if (!playing) {
      unregisterNoisy()
      // Keep focus through a call or a short interruption.
      if (!resumeOnGain) release()
      return
    }
    if (resumeOnGain) {
      onCommand("pause")
      return
    }
    if (!held) {
      when (audioManager.requestAudioFocus(request)) {
        AudioManager.AUDIOFOCUS_REQUEST_GRANTED -> held = true
        AudioManager.AUDIOFOCUS_REQUEST_DELAYED -> {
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
  }

  fun release() {
    unregisterNoisy()
    if (held) audioManager.abandonAudioFocusRequest(request)
    held = false
    resumeOnGain = false
  }

  private fun onFocusChange(change: Int) {
    when (change) {
      AudioManager.AUDIOFOCUS_GAIN -> {
        val resume = resumeOnGain
        resumeOnGain = false
        if (resume) onCommand("play")
      }
      AudioManager.AUDIOFOCUS_LOSS_TRANSIENT -> pauseFor(resume = true)
      AudioManager.AUDIOFOCUS_LOSS -> {
        release()
        pauseFor(resume = false)
      }
      // AUDIOFOCUS_LOSS_TRANSIENT_CAN_DUCK: Android lowers the volume itself.
    }
  }

  private fun pauseFor(resume: Boolean) {
    resumeOnGain = resume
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
