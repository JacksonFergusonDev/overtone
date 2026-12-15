package com.jacksonferguson.overtone

import android.Manifest
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.os.Environment
import android.provider.DocumentsContract
import android.provider.Settings
import android.webkit.JavascriptInterface
import android.webkit.WebView
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.ActivityResultLauncher
import androidx.activity.result.contract.ActivityResultContracts
import androidx.core.app.ActivityCompat
import androidx.core.content.ContextCompat
import org.json.JSONObject
import java.util.concurrent.atomic.AtomicReference

class MainActivity : TauriActivity() {
  private var webView: WebView? = null
  private lateinit var folderPickerLauncher: ActivityResultLauncher<Uri?>

  override fun onCreate(savedInstanceState: Bundle?) {
    enableEdgeToEdge()
    folderPickerLauncher = registerForActivityResult(
      ActivityResultContracts.OpenDocumentTree(),
    ) { uri ->
      deliverPick(uri)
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
    fun hasStorageAccess(): Boolean = this@MainActivity.hasStorageAccess()

    @JavascriptInterface
    fun requestStorageAccess() {
      runOnUiThread { this@MainActivity.requestStorageAccess() }
    }
  }

  companion object {
    private const val REQUEST_STORAGE = 1001
    private const val PREF_STORAGE_ASKED = "storage_asked"

    /** Outlives the activity, which Android may recreate behind the picker. */
    private val pickedFolder = AtomicReference<String?>(null)
  }
}
