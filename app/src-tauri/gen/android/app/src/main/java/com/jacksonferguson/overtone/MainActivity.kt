package com.jacksonferguson.overtone

import android.Manifest
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.graphics.Color
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.os.Environment
import android.os.PowerManager
import android.provider.DocumentsContract
import android.provider.OpenableColumns
import android.provider.Settings
import android.view.Surface
import android.view.SurfaceHolder
import android.view.SurfaceView
import android.view.View
import android.view.ViewGroup
import android.webkit.JavascriptInterface
import android.webkit.WebView
import android.widget.FrameLayout
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.ActivityResultLauncher
import androidx.activity.result.contract.ActivityResultContracts
import androidx.core.app.ActivityCompat
import androidx.core.content.ContextCompat
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.util.concurrent.atomic.AtomicReference
import kotlin.math.roundToInt

class MainActivity : TauriActivity() {
  private var webView: WebView? = null
  private var underlayView: SurfaceView? = null
  private lateinit var folderPickerLauncher: ActivityResultLauncher<Uri?>
  private lateinit var filesPickerLauncher: ActivityResultLauncher<Array<String>>

  external fun nativeOnSurfaceCreated(surface: Surface)
  external fun nativeOnSurfaceChanged(width: Int, height: Int)
  external fun nativeOnSurfaceDestroyed()

  override fun onCreate(savedInstanceState: Bundle?) {
    enableEdgeToEdge()
    window.decorView.setBackgroundColor(APP_BG_COLOR)
    folderPickerLauncher = registerForActivityResult(
      ActivityResultContracts.OpenDocumentTree(),
    ) { uri ->
      deliverPick(uri)
    }
    filesPickerLauncher = registerForActivityResult(
      ActivityResultContracts.OpenMultipleDocuments(),
    ) { uris ->
      deliverFilePicks(uris)
    }
    super.onCreate(savedInstanceState)
    // Settings keeps offering this, so ask at launch only once.
    val prefs = getPreferences(MODE_PRIVATE)
    if (!hasStorageAccess() && !prefs.getBoolean(PREF_STORAGE_ASKED, false)) {
      requestStorageAccess()
    }
  }

  override fun onWebViewCreate(webView: WebView) {
    super.onWebViewCreate(webView)
    this.webView = webView
    webView.addJavascriptInterface(AndroidBridge(), "OvertoneAndroid")
  }

  /** Called whenever a drawing thread starts. */
  fun attachUnderlay() {
    runOnUiThread {
      val view = ensureUnderlay() ?: return@runOnUiThread
      // A thread that replaces one that stopped missed these events.
      val holder = view.holder
      if (holder.surface?.isValid == true) {
        nativeOnSurfaceCreated(holder.surface)
        nativeOnSurfaceChanged(holder.surfaceFrame.width(), holder.surfaceFrame.height())
      }
    }
  }

  /**
   * The view behind the page, added if this activity has none yet. Android may
   * recreate the activity while the drawing thread lives on, so this can't
   * wait for `attachUnderlay`.
   */
  private fun ensureUnderlay(): SurfaceView? {
    underlayView?.let { return it }
    val page = webView ?: return null
    val parent = page.parent as? ViewGroup ?: return null
    val surfaceView = SurfaceView(this).apply {
      visibility = View.GONE
      layoutParams = FrameLayout.LayoutParams(
        ViewGroup.LayoutParams.MATCH_PARENT,
        ViewGroup.LayoutParams.MATCH_PARENT,
      )
      holder.addCallback(object : SurfaceHolder.Callback {
        override fun surfaceCreated(holder: SurfaceHolder) {
          nativeOnSurfaceCreated(holder.surface)
        }

        override fun surfaceChanged(
          holder: SurfaceHolder,
          format: Int,
          width: Int,
          height: Int,
        ) {
          nativeOnSurfaceChanged(width, height)
        }

        override fun surfaceDestroyed(holder: SurfaceHolder) {
          nativeOnSurfaceDestroyed()
        }
      })
    }
    parent.addView(surfaceView, 0)
    underlayView = surfaceView
    return surfaceView
  }

  fun setUnderlayArea(x: Float, y: Float, width: Float, height: Float) {
    runOnUiThread {
      val view = ensureUnderlay() ?: return@runOnUiThread
      val density = resources.displayMetrics.density
      val params = (view.layoutParams as? FrameLayout.LayoutParams)
        ?: FrameLayout.LayoutParams(1, 1)
      params.leftMargin = (x * density).roundToInt()
      params.topMargin = (y * density).roundToInt()
      params.width = (width * density).roundToInt().coerceAtLeast(1)
      params.height = (height * density).roundToInt().coerceAtLeast(1)
      view.layoutParams = params
    }
  }

  fun setUnderlayVisible(visible: Boolean) {
    runOnUiThread {
      val view = (if (visible) ensureUnderlay() else underlayView) ?: return@runOnUiThread
      val page = webView
      if (visible) {
        page?.setBackgroundColor(Color.TRANSPARENT)
        view.visibility = View.VISIBLE
      } else {
        view.visibility = View.GONE
        page?.setBackgroundColor(APP_BG_COLOR)
      }
    }
  }

  fun getDisplayRefreshRate(): Float {
    val rate = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
      display?.refreshRate
    } else {
      @Suppress("DEPRECATION")
      windowManager.defaultDisplay?.refreshRate
    }
    return if (rate != null && rate.isFinite() && rate > 0f) rate else 60f
  }

  fun isDisplayPowerSaving(): Boolean {
    val pm = getSystemService(Context.POWER_SERVICE) as? PowerManager ?: return false
    if (pm.isPowerSaveMode) return true
    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
      return pm.currentThermalStatus >= PowerManager.THERMAL_STATUS_SEVERE
    }
    return false
  }

  /** Keeps the result of the folder picker for the page and tells it to look. */
  private fun deliverPick(uri: Uri?) {
    val result = JSONObject()
    if (uri != null) {
      val path = resolveTreeUri(uri)
      if (path != null) result.put("path", path) else result.put("error", "unsupported")
    }
    deliverResult(result)
  }

  private fun deliverResult(result: JSONObject) {
    // Held here rather than passed to the page, which may be reloading
    // because Android recreated the activity behind the picker.
    pickedFolder.set(result.toString())
    webView?.evaluateJavascript("window.__overtoneFolderPicked?.()", null)
  }

  /** Resolves picked files (or stages content-URI copies into app cache) off the UI thread. */
  private fun deliverFilePicks(uris: List<Uri>) {
    if (uris.isEmpty()) {
      deliverFilesResult(JSONObject())
      return
    }
    Thread {
      val resolved = JSONArray()
      val stageRoot = File(cacheDir, "check-picked")
      stageRoot.deleteRecursively()
      for ((index, uri) in uris.withIndex()) {
        val direct = resolveDocumentUri(uri)
        if (direct != null && File(direct).let { it.isFile && it.canRead() }) {
          resolved.put(direct)
          continue
        }
        val staged = stageContentUri(uri, stageRoot, index)
        if (staged != null) {
          resolved.put(staged)
        }
      }
      val result = JSONObject()
      if (resolved.length() > 0) {
        result.put("paths", resolved)
      } else {
        result.put("error", "unreadable")
      }
      deliverFilesResult(result)
    }.start()
  }

  private fun deliverFilesResult(result: JSONObject) {
    pickedFiles.set(result.toString())
    runOnUiThread {
      webView?.evaluateJavascript("window.__overtoneFilesPicked?.()", null)
    }
  }

  private fun resolveDocumentUri(uri: Uri): String? {
    val docId = try {
      DocumentsContract.getDocumentId(uri)
    } catch (_: Exception) {
      return null
    }
    val shared = Environment.getExternalStorageDirectory().absolutePath
    return when (uri.authority) {
      "com.android.externalstorage.documents" -> {
        val volume = docId.substringBefore(':')
        val relative = docId.substringAfter(':', "").trim('/')
        val base = when {
          volume.equals("primary", ignoreCase = true) -> shared
          volume.equals("home", ignoreCase = true) -> "$shared/Documents"
          volume.isNotEmpty() -> "/storage/$volume"
          else -> return null
        }
        if (relative.isEmpty()) base else "$base/$relative"
      }
      "com.android.providers.downloads.documents" ->
        if (docId.startsWith("raw:/")) docId.removePrefix("raw:") else null
      else -> null
    }
  }

  private fun stageContentUri(uri: Uri, stageRoot: File, index: Int): String? {
    val rawName = queryDisplayName(uri) ?: "file-$index"
    val safeName = rawName.substringAfterLast('/').substringAfterLast('\\')
      .filter { it >= ' ' && it != ':' }
      .ifEmpty { "file-$index" }
      .take(255)
    val slot = File(stageRoot, String.format("%04d", index))
    if (!slot.mkdirs() && !slot.isDirectory) return null
    val dest = File(slot, safeName)
    return try {
      contentResolver.openInputStream(uri)?.use { input ->
        dest.outputStream().use { output -> input.copyTo(output) }
      } ?: return null
      dest.absolutePath
    } catch (_: Exception) {
      dest.delete()
      null
    }
  }

  private fun queryDisplayName(uri: Uri): String? = try {
    contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use { cursor ->
      val col = cursor.getColumnIndex(OpenableColumns.DISPLAY_NAME)
      if (col >= 0 && cursor.moveToFirst()) cursor.getString(col) else null
    }
  } catch (_: Exception) {
    null
  }

  /** The file system path of a picked folder, or null where it has none. */
  private fun resolveTreeUri(uri: Uri): String? {
    val docId = try {
      DocumentsContract.getTreeDocumentId(uri)
    } catch (_: Exception) {
      return null
    }
    val shared = Environment.getExternalStorageDirectory().absolutePath
    return when (uri.authority) {
      "com.android.externalstorage.documents" -> {
        val volume = docId.substringBefore(':')
        val relative = docId.substringAfter(':', "").trim('/')
        val base = when {
          volume.equals("primary", ignoreCase = true) -> shared
          volume.equals("home", ignoreCase = true) -> "$shared/Documents"
          volume.isNotEmpty() -> "/storage/$volume"
          else -> return null
        }
        if (relative.isEmpty()) base else "$base/$relative"
      }
      "com.android.providers.downloads.documents" -> when {
        docId == "downloads" -> "$shared/${Environment.DIRECTORY_DOWNLOADS}"
        docId.startsWith("raw:/") -> docId.removePrefix("raw:")
        else -> null
      }
      // Cloud storage and other apps' files have no path to scan.
      else -> null
    }
  }

  private fun missingStoragePermissions(): List<String> = listOf(
    Manifest.permission.READ_EXTERNAL_STORAGE,
    Manifest.permission.WRITE_EXTERNAL_STORAGE,
  ).filter {
    ContextCompat.checkSelfPermission(this, it) != PackageManager.PERMISSION_GRANTED
  }

  private fun hasStorageAccess(): Boolean =
    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
      Environment.isExternalStorageManager()
    } else {
      missingStoragePermissions().isEmpty()
    }

  private fun requestStorageAccess() {
    val prefs = getPreferences(MODE_PRIVATE)
    val asked = prefs.getBoolean(PREF_STORAGE_ASKED, false)
    prefs.edit().putBoolean(PREF_STORAGE_ASKED, true).apply()
    val thisApp = Uri.parse("package:$packageName")
    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
      openFirstAvailable(
        Intent(Settings.ACTION_MANAGE_APP_ALL_FILES_ACCESS_PERMISSION, thisApp),
        Intent(Settings.ACTION_MANAGE_ALL_FILES_ACCESS_PERMISSION),
        Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, thisApp),
      )
      return
    }
    val missing = missingStoragePermissions()
    if (missing.isEmpty()) return
    // After "Don't ask again" the system ignores requests, which leaves the
    // app's page in system settings.
    val ignored = asked && missing.none {
      ActivityCompat.shouldShowRequestPermissionRationale(this, it)
    }
    if (ignored) {
      openFirstAvailable(Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, thisApp))
    } else {
      ActivityCompat.requestPermissions(this, missing.toTypedArray(), REQUEST_STORAGE)
    }
  }

  /** Opens the first of `intents` that this device has a screen for. */
  private fun openFirstAvailable(vararg intents: Intent) {
    for (intent in intents) {
      try {
        startActivity(intent)
        return
      } catch (_: Exception) {
        // Some devices, such as TVs, lack these screens.
      }
    }
  }

  private inner class AndroidBridge {
    @JavascriptInterface
    fun pickFolder() {
      runOnUiThread {
        try {
          folderPickerLauncher.launch(null)
        } catch (_: Exception) {
          deliverResult(JSONObject().put("error", "unavailable"))
        }
      }
    }

    /** The folder picker's result as JSON, once, or null if there is none. */
    @JavascriptInterface
    fun takePickedFolder(): String? = pickedFolder.getAndSet(null)

    @JavascriptInterface
    fun pickFiles() {
      runOnUiThread {
        try {
          filesPickerLauncher.launch(arrayOf("*/*"))
        } catch (_: Exception) {
          deliverFilesResult(JSONObject().put("error", "unavailable"))
        }
      }
    }

    /** The file picker's result as JSON, once, or null if there is none. */
    @JavascriptInterface
    fun takePickedFiles(): String? = pickedFiles.getAndSet(null)

    @JavascriptInterface
    fun hasStorageAccess(): Boolean = this@MainActivity.hasStorageAccess()

    @JavascriptInterface
    fun requestStorageAccess() {
      runOnUiThread { this@MainActivity.requestStorageAccess() }
    }
  }

  companion object {
    private const val REQUEST_STORAGE = 1001
    private const val APP_BG_COLOR = 0xFF0B1120.toInt()
    private const val PREF_STORAGE_ASKED = "storage_asked"

    /** Outlives the activity, which Android may recreate behind the picker. */
    private val pickedFolder = AtomicReference<String?>(null)
    private val pickedFiles = AtomicReference<String?>(null)
  }
}
