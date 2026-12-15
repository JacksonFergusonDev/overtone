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

class MainActivity : TauriActivity() {
  private var webView: WebView? = null
  private lateinit var folderPickerLauncher: ActivityResultLauncher<Uri?>

  override fun onCreate(savedInstanceState: Bundle?) {
    enableEdgeToEdge()
    folderPickerLauncher = registerForActivityResult(
      ActivityResultContracts.OpenDocumentTree(),
    ) { uri ->
      deliverPickedFolder(uri?.let(::resolveTreeUri))
    }
    super.onCreate(savedInstanceState)
    ensureStoragePermission()
  }

  override fun onWebViewCreate(webView: WebView) {
    super.onWebViewCreate(webView)
    this.webView = webView
    webView.addJavascriptInterface(AndroidBridge(), "OvertoneAndroid")
  }

  private fun deliverPickedFolder(path: String?) {
    val encoded = if (path != null) JSONObject.quote(path) else "null"
    runOnUiThread {
      webView?.evaluateJavascript("window.__overtoneFolderPicked?.($encoded)", null)
    }
  }

  private fun resolveTreeUri(uri: Uri): String? {
    val docId = try {
      DocumentsContract.getTreeDocumentId(uri)
    } catch (_: Exception) {
      return null
    }
    val parts = docId.split(":", limit = 2)
    if (parts.isEmpty()) return null
    val volume = parts[0]
    val relative = parts.getOrNull(1)?.trim('/') ?: ""
    val base = when {
      volume.equals("primary", ignoreCase = true) ->
        Environment.getExternalStorageDirectory().absolutePath
      volume.equals("home", ignoreCase = true) ->
        "${Environment.getExternalStorageDirectory().absolutePath}/Documents"
      volume.isNotEmpty() -> "/storage/$volume"
      else -> return null
    }
    return if (relative.isEmpty()) base else "$base/$relative"
  }

  private fun ensureStoragePermission() {
    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
      if (!Environment.isExternalStorageManager()) {
        val intent = Intent(
          Settings.ACTION_MANAGE_APP_ALL_FILES_ACCESS_PERMISSION,
          Uri.parse("package:$packageName"),
        )
        try {
          startActivity(intent)
        } catch (_: Exception) {
          startActivity(Intent(Settings.ACTION_MANAGE_ALL_FILES_ACCESS_PERMISSION))
        }
      }
    } else {
      val needed = arrayOf(
        Manifest.permission.READ_EXTERNAL_STORAGE,
        Manifest.permission.WRITE_EXTERNAL_STORAGE,
      ).filter {
        ContextCompat.checkSelfPermission(this, it) != PackageManager.PERMISSION_GRANTED
      }
      if (needed.isNotEmpty()) {
        ActivityCompat.requestPermissions(this, needed.toTypedArray(), REQUEST_STORAGE)
      }
    }
  }

  private inner class AndroidBridge {
    @JavascriptInterface
    fun pickFolder() {
      runOnUiThread {
        folderPickerLauncher.launch(null)
      }
    }
  }

  companion object {
    private const val REQUEST_STORAGE = 1001
  }
}
