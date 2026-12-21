package com.jacksonferguson.overtone

import android.app.Activity
import app.tauri.annotation.Command
import app.tauri.annotation.InvokeArg
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Channel
import app.tauri.plugin.Invoke
import app.tauri.plugin.JSObject
import app.tauri.plugin.Plugin

@InvokeArg
class PlaybackUpdate {
  var title = ""
  var artist: String? = null
  var album: String? = null
  var artwork: String? = null
  var elapsedSec = 0.0
  var durationSec = 0.0
  var playing = false
  var canSkip = false
}

@InvokeArg
class PlaybackSubscription {
  lateinit var channel: Channel
}

@TauriPlugin
class PlaybackPlugin(private val activity: Activity) : Plugin(activity) {
  @Command
  fun subscribe(invoke: Invoke) {
    val channel = invoke.parseArgs(PlaybackSubscription::class.java).channel
    activity.runOnUiThread {
      PlaybackService.onCommand = { kind, positionMs ->
        val command = JSObject().put("kind", kind)
        if (positionMs != null) command.put("position_sec", positionMs / 1000.0)
        channel.send(command)
      }
      invoke.resolve()
    }
  }

  @Command
  fun publish(invoke: Invoke) {
    val update = invoke.parseArgs(PlaybackUpdate::class.java)
    activity.runOnUiThread {
      PlaybackService.publish(activity.applicationContext, update)
      invoke.resolve()
    }
  }

  @Command
  fun release(invoke: Invoke) {
    activity.runOnUiThread {
      PlaybackService.publish(activity.applicationContext, null)
      invoke.resolve()
    }
  }
}
