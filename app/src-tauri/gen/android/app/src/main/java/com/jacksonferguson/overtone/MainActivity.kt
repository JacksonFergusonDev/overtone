package com.jacksonferguson.overtone

import android.Manifest
import android.app.SearchManager
import android.content.ActivityNotFoundException
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.graphics.Color
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.os.Environment
import android.os.PowerManager
import android.os.SystemClock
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
import android.widget.Toast
import androidx.activity.OnBackPressedCallback
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.ActivityResultLauncher
import androidx.activity.result.contract.ActivityResultContracts
import androidx.core.app.ActivityCompat
import androidx.core.content.ContextCompat
import androidx.core.content.FileProvider
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.lang.ref.WeakReference
import java.util.UUID
import java.util.concurrent.atomic.AtomicReference
import kotlin.math.roundToInt

class MainActivity : TauriActivity() {
  private var webView: WebView? = null
  private var underlayView: SurfaceView? = null
  private lateinit var folderPickerLauncher: ActivityResultLauncher<Uri?>
  private lateinit var setsFolderPickerLauncher: ActivityResultLauncher<Uri?>
  private lateinit var checkFolderPickerLauncher: ActivityResultLauncher<Uri?>
  private lateinit var checkFilesPickerLauncher: ActivityResultLauncher<Array<String>>

  private var lastBackPress = 0L

  external fun nativeOnSurfaceCreated(surface: Surface)
  external fun nativeOnSurfaceChanged(width: Int, height: Int)
  external fun nativeOnSurfaceDestroyed()

  override fun onCreate(savedInstanceState: Bundle?) {
    enableEdgeToEdge()
    window.decorView.setBackgroundColor(APP_BG_COLOR)
    folderPickerLauncher = registerForActivityResult(
      ActivityResultContracts.OpenDocumentTree(),
    ) { uri ->
      pickedFolder.set(folderResult(uri).toString())
      notifyPage("__overtoneFolderPicked")
    }
    setsFolderPickerLauncher = registerForActivityResult(
      ActivityResultContracts.OpenDocumentTree(),
    ) { uri ->
      pickedSetsFolder.set(folderResult(uri).toString())
      notifyPage("__overtoneSetsFolderPicked")
    }
    // Separate from the library's picker, so Android returns each result to
    // the screen that asked even after it recreated the activity.
    checkFolderPickerLauncher = registerForActivityResult(
      ActivityResultContracts.OpenDocumentTree(),
    ) { uri ->
      deliverCheckFolder(folderResult(uri))
    }
    checkFilesPickerLauncher = registerForActivityResult(
      ActivityResultContracts.OpenMultipleDocuments(),
    ) { uris ->
      deliverCheckFiles(uris)
    }
    if (!checkFilesCleaned) {
      // Left behind when Android ended the app during or after a check.
      checkFilesCleaned = true
      checkFilesDir().deleteRecursively()
    }
    super.onCreate(savedInstanceState)
    onBackPressedDispatcher.addCallback(this, object : OnBackPressedCallback(true) {
      override fun handleOnBackPressed() {
        handleBack()
      }
    })
    // Settings keeps offering this, so ask at launch only once.
    val prefs = getPreferences(MODE_PRIVATE)
    if (!hasStorageAccess() && !prefs.getBoolean(PREF_STORAGE_ASKED, false)) {
      requestStorageAccess()
    }
  }

  /**
   * Lets the page close whatever is open first. At the root, the first back
   * shows a hint and a second within two seconds backgrounds the app.
   */
  private fun handleBack() {
    val page = webView
    if (page == null) {
      confirmExit()
      return
    }
    page.evaluateJavascript("window.__overtoneBack ? window.__overtoneBack() : false") { result ->
      if (result != "true") confirmExit()
    }
  }

  private fun confirmExit() {
    val now = SystemClock.elapsedRealtime()
    if (lastBackPress != 0L && now - lastBackPress <= BACK_EXIT_WINDOW_MS) {
      lastBackPress = 0L
      moveTaskToBack(true)
      return
    }
    lastBackPress = now
    Toast.makeText(this, "Swipe back again to go home", Toast.LENGTH_SHORT).show()
  }

  override fun onWebViewCreate(webView: WebView) {
    super.onWebViewCreate(webView)
    this.webView = webView
    currentWebView = WeakReference(webView)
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

  private fun folderResult(uri: Uri?): JSONObject {
    val result = JSONObject()
    if (uri != null) {
      val path = resolveTreeUri(uri)
      if (path != null) result.put("path", path) else result.put("error", "unsupported")
    }
    return result
  }

  /**
   * Tells the page to take a picker result. Results are held in the companion
   * object rather than passed here, because the page may be reloading after
   * Android recreated the activity behind the picker.
   */
  private fun notifyPage(callback: String) {
    runOnUiThread {
      // A copy can outlast the activity that started it.
      currentWebView?.get()?.evaluateJavascript("window.$callback?.()", null)
    }
  }

  private fun deliverCheckFolder(result: JSONObject) {
    pickedCheckFolder.set(result.toString())
    notifyPage("__overtoneCheckPicked")
  }

  private fun deliverCheckFilesResult(result: JSONObject) {
    pickedCheckFiles.set(result.toString())
    notifyPage("__overtoneCheckPicked")
  }

  /** Picked copies and extracted archives. `state.rs` uses the same folder. */
  private fun checkFilesDir() = File(cacheDir, "check-files")

  /**
   * Resolves picked files off the UI thread, copying those without a file
   * system path into a folder that the check session deletes when it ends.
   */
  private fun deliverCheckFiles(uris: List<Uri>) {
    if (uris.isEmpty()) {
      deliverCheckFilesResult(JSONObject())
      return
    }
    Thread {
      val paths = JSONArray()
      val failed = JSONArray()
      val stageRoot = File(checkFilesDir(), "pick-${UUID.randomUUID()}")
      for ((index, uri) in uris.withIndex()) {
        val direct = resolveDocumentUri(uri)
        if (direct != null && File(direct).let { it.isFile && it.canRead() }) {
          paths.put(direct)
          continue
        }
        val name = safeFileName(queryDisplayName(uri), index)
        val staged = stageContentUri(uri, File(stageRoot, "$index"), name)
        if (staged != null) paths.put(staged) else failed.put(name)
      }
      if (paths.length() == 0) stageRoot.deleteRecursively()
      deliverCheckFilesResult(JSONObject().put("paths", paths).put("failed", failed))
    }.start()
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

  /** A file name that fits the file system's 255-byte limit and keeps its extension. */
  private fun safeFileName(displayName: String?, index: Int): String {
    val name = displayName.orEmpty()
      .substringAfterLast('/').substringAfterLast('\\')
      .filter { it >= ' ' && it != ':' }
    if (name.isEmpty() || name == "." || name == "..") return "file-$index"
    if (name.toByteArray().size <= 255) return name
    return "${name.take(60)}.${name.substringAfterLast('.', "").take(10)}"
  }

  private fun stageContentUri(uri: Uri, slot: File, name: String): String? {
    val dest = File(slot, name)
    return try {
      slot.mkdirs()
      val input = contentResolver.openInputStream(uri) ?: return null
      input.use { source -> dest.outputStream().use { source.copyTo(it) } }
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
    fun deviceName(): String? = try {
      Settings.Global.getString(contentResolver, Settings.Global.DEVICE_NAME)
    } catch (_: SecurityException) {
      null
    }

    @JavascriptInterface
    fun pickFolder() {
      runOnUiThread {
        try {
          folderPickerLauncher.launch(null)
        } catch (_: Exception) {
          pickedFolder.set(JSONObject().put("error", "unavailable").toString())
          notifyPage("__overtoneFolderPicked")
        }
      }
    }

    /** The library folder picker's result as JSON, once, or null if there is none. */
    @JavascriptInterface
    fun takePickedFolder(): String? = pickedFolder.getAndSet(null)

    @JavascriptInterface
    fun openSoundCloudSearch(term: String): Boolean {
      if (term.isBlank()) return false
      val search = Intent(Intent.ACTION_SEARCH)
        .setPackage("com.soundcloud.android")
        .putExtra(SearchManager.QUERY, term)
      return try {
        // Android search activities can omit CATEGORY_DEFAULT, so find the
        // registered handler and address it explicitly.
        val target = packageManager.queryIntentActivities(search, 0)
          .firstOrNull { it.activityInfo.exported }?.activityInfo ?: return false
        startActivity(search.setClassName(target.packageName, target.name))
        true
      } catch (_: ActivityNotFoundException) {
        false
      } catch (_: SecurityException) {
        false
      }
    }

    @JavascriptInterface
    fun pickSetsFolder() {
      runOnUiThread {
        try {
          setsFolderPickerLauncher.launch(null)
        } catch (_: Exception) {
          pickedSetsFolder.set(JSONObject().put("error", "unavailable").toString())
          notifyPage("__overtoneSetsFolderPicked")
        }
      }
    }

    @JavascriptInterface
    fun takePickedSetsFolder(): String? = pickedSetsFolder.getAndSet(null)

    @JavascriptInterface
    fun pickCheckFolder() {
      runOnUiThread {
        try {
          checkFolderPickerLauncher.launch(null)
        } catch (_: Exception) {
          deliverCheckFolder(JSONObject().put("error", "unavailable"))
        }
      }
    }

    /** The folder picked for a check as JSON, once, or null if there is none. */
    @JavascriptInterface
    fun takePickedCheckFolder(): String? = pickedCheckFolder.getAndSet(null)

    @JavascriptInterface
    fun pickCheckFiles() {
      runOnUiThread {
        try {
          checkFilesPickerLauncher.launch(arrayOf("*/*"))
        } catch (_: Exception) {
          deliverCheckFilesResult(JSONObject().put("error", "unavailable"))
        }
      }
    }

    /** The files picked for a check as JSON, once, or null if there are none. */
    @JavascriptInterface
    fun takePickedCheckFiles(): String? = pickedCheckFiles.getAndSet(null)

    @JavascriptInterface
    fun hasStorageAccess(): Boolean = this@MainActivity.hasStorageAccess()

    @JavascriptInterface
    fun requestStorageAccess() {
      runOnUiThread { this@MainActivity.requestStorageAccess() }
    }

    @JavascriptInterface
    fun canInstallPackages(): Boolean = packageManager.canRequestPackageInstalls()

    /**
     * Launches Android's package installer for an APK inside `cacheDir/updates`,
     * or opens the "Install unknown apps" settings screen if permission has not
     * been granted yet.
     */
    @JavascriptInterface
    fun installApk(path: String): String {
      return try {
        val updatesRoot = File(cacheDir, "updates").canonicalFile
        val apkFile = File(path).canonicalFile
        val rootPrefix = updatesRoot.path + File.separator
        if (!apkFile.isFile || !apkFile.path.startsWith(rootPrefix)) {
          return "error:invalid_path"
        }
        if (!packageManager.canRequestPackageInstalls()) {
          runOnUiThread {
            openFirstAvailable(
              Intent(
                Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES,
                Uri.parse("package:$packageName")
              ),
              Intent(
                Settings.ACTION_APPLICATION_DETAILS_SETTINGS,
                Uri.parse("package:$packageName")
              )
            )
          }
          return "needs_permission"
        }
        val uri = FileProvider.getUriForFile(
          this@MainActivity,
          "$packageName.fileprovider",
          apkFile
        )
        val intent = Intent(Intent.ACTION_VIEW).apply {
          setDataAndType(uri, "application/vnd.android.package-archive")
          addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_ACTIVITY_NEW_TASK)
        }
        runOnUiThread {
          startActivity(intent)
        }
        "launched"
      } catch (e: Exception) {
        "error:${e.message ?: e.javaClass.simpleName}"
      }
    }
  }

  companion object {
    private const val REQUEST_STORAGE = 1001
    private const val APP_BG_COLOR = 0xFF0B1120.toInt()
    private const val PREF_STORAGE_ASKED = "storage_asked"
    private const val BACK_EXIT_WINDOW_MS = 2000L

    /** Outlives the activity, which Android may recreate behind the picker. */
    private val pickedFolder = AtomicReference<String?>(null)
    private val pickedSetsFolder = AtomicReference<String?>(null)
    private val pickedCheckFolder = AtomicReference<String?>(null)
    private val pickedCheckFiles = AtomicReference<String?>(null)
    private var checkFilesCleaned = false
    /** The page on screen, which may belong to a newer activity. */
    @Volatile
    private var currentWebView: WeakReference<WebView>? = null
  }
}
