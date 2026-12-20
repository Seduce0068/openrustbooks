package com.openrustbooks.gpui

import android.app.Activity
import android.app.NativeActivity
import android.content.Intent
import android.net.Uri
import android.os.Bundle
import android.provider.OpenableColumns
import android.view.inputmethod.InputMethodManager
import androidx.core.view.ViewCompat
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import java.io.ByteArrayOutputStream
import java.io.File
import java.io.FileOutputStream

/**
 * NativeActivity host for the GPUI Android Phase 1/2 window.
 *
 * Forwards edge-to-edge WindowInsets, IME height, SAF EPUB picker results, and
 * ACTION_SEND shared text to the Rust JNI bridge
 * (`com.openrustbooks.gpui.MainActivity` symbol prefix).
 */
class MainActivity : NativeActivity() {
    companion object {
        private const val REQUEST_OPEN_EPUB = 0x4550
        private const val MIME_EPUB = "application/epub+zip"
        private const val MAX_SAF_BYTES = 256L * 1024L * 1024L
        private const val UNKNOWN_SIZE = -1L
        private const val CACHE_DIR_NAME = "saf-import"
    }

    private var lastSharedText: String? = null

    private data class DocumentMetadata(
        val displayName: String,
        val sizeBytes: Long,
    )

    private external fun nativeOnWindowInsetsChanged(
        top: Int,
        bottom: Int,
        left: Int,
        right: Int,
        imeBottom: Int,
    )

    private external fun nativeOnImeHeightChanged(imeBottom: Int)

    private external fun nativeOnEpubPicked(
        uri: String,
        displayName: String,
        sizeBytes: Long,
    )

    private external fun nativeOnSharedTextReceived(text: String)

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        WindowCompat.setDecorFitsSystemWindows(window, false)
        val decorView = window.decorView
        ViewCompat.setOnApplyWindowInsetsListener(decorView) { view, insets ->
            val systemBars = insets.getInsets(
                WindowInsetsCompat.Type.systemBars() or
                    WindowInsetsCompat.Type.displayCutout()
            )
            val ime = insets.getInsets(WindowInsetsCompat.Type.ime())
            nativeOnWindowInsetsChanged(
                systemBars.top,
                systemBars.bottom,
                systemBars.left,
                systemBars.right,
                ime.bottom,
            )
            ViewCompat.onApplyWindowInsets(view, insets)
        }
        ViewCompat.requestApplyInsets(decorView)
        handleShareIntent(intent)
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
        handleShareIntent(intent)
    }

    private fun handleShareIntent(intent: Intent?) {
        val shareIntent = intent ?: return
        if (shareIntent.action != Intent.ACTION_SEND) return
        val mimeType = shareIntent.type
        if (mimeType != null && mimeType != "text/plain") return
        val body = shareIntent.getCharSequenceExtra(Intent.EXTRA_TEXT)?.toString()?.trim()
        val subject = shareIntent.getStringExtra(Intent.EXTRA_SUBJECT)?.trim()
        val sharedText = body?.takeIf { it.isNotEmpty() }
            ?: subject?.takeIf { it.isNotEmpty() }
            ?: return
        if (sharedText == lastSharedText) return
        lastSharedText = sharedText
        nativeOnSharedTextReceived(sharedText)
    }

    /** Launch the SAF document picker restricted to EPUB files. */
    @Suppress("DEPRECATION")
    fun openEpubPicker() {
        val intent = Intent(Intent.ACTION_OPEN_DOCUMENT).apply {
            addCategory(Intent.CATEGORY_OPENABLE)
            type = MIME_EPUB
            putExtra(Intent.EXTRA_MIME_TYPES, arrayOf(MIME_EPUB))
            addFlags(
                Intent.FLAG_GRANT_READ_URI_PERMISSION or
                    Intent.FLAG_GRANT_PERSISTABLE_URI_PERMISSION
            )
        }
        try {
            startActivityForResult(intent, REQUEST_OPEN_EPUB)
        } catch (_: Exception) {
            // Fail closed: no native callback when the picker cannot start.
        }
    }

    @Deprecated("Deprecated in Java")
    @Suppress("DEPRECATION")
    override fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?) {
        super.onActivityResult(requestCode, resultCode, data)
        if (requestCode != REQUEST_OPEN_EPUB || resultCode != Activity.RESULT_OK) {
            return
        }
        val uri = data?.data ?: return
        if (uri.scheme != "content") {
            return
        }
        val metadata = queryDocumentMetadata(uri) ?: return
        try {
            contentResolver.takePersistableUriPermission(
                uri,
                Intent.FLAG_GRANT_READ_URI_PERMISSION,
            )
        } catch (_: SecurityException) {
            // Not all providers grant persistable permission; URI read still works.
        }
        nativeOnEpubPicked(uri.toString(), metadata.displayName, metadata.sizeBytes)
    }

    /** Show the soft keyboard through the focused decor view. */
    fun showSoftInput() {
        val inputMethodManager =
            getSystemService(INPUT_METHOD_SERVICE) as? InputMethodManager ?: return
        val target = currentFocus ?: window.decorView
        target.requestFocus()
        inputMethodManager.showSoftInput(target, InputMethodManager.SHOW_IMPLICIT)
    }

    /** Hide the soft keyboard and clear decor focus. */
    fun hideSoftInput() {
        val inputMethodManager =
            getSystemService(INPUT_METHOD_SERVICE) as? InputMethodManager ?: return
        val target = currentFocus ?: window.decorView
        inputMethodManager.hideSoftInputFromWindow(target.windowToken, 0)
        target.clearFocus()
    }

    /** Copy a picked SAF EPUB into the app cache with a bounded, sanitized name. */
    fun copyEpubToCache(uri: Uri, displayName: String, sizeBytes: Long): File? {
        if (uri.scheme != "content") return null
        if (sizeBytes > MAX_SAF_BYTES) return null
        val safeName = sanitizeCacheName(displayName) ?: return null
        val dir = File(cacheDir, CACHE_DIR_NAME)
        if (!dir.exists() && !dir.mkdirs()) return null
        val target = File(dir, safeName)
        val part = File(dir, ".$safeName.part")
        return try {
            val input = contentResolver.openInputStream(uri) ?: return null
            input.use { stream ->
                FileOutputStream(part).use { output ->
                    val buffer = ByteArray(64 * 1024)
                    var total = 0L
                    while (true) {
                        val read = stream.read(buffer)
                        if (read < 0) break
                        total += read.toLong()
                        if (total > MAX_SAF_BYTES) {
                            part.delete()
                            return null
                        }
                        output.write(buffer, 0, read)
                    }
                    output.flush()
                }
            }
            if (part.length() > MAX_SAF_BYTES) {
                part.delete()
                null
            } else {
                if (target.exists()) target.delete()
                if (!part.renameTo(target)) {
                    part.delete()
                    null
                } else {
                    target
                }
            }
        } catch (_: Exception) {
            part.delete()
            null
        }
    }

    /** Read a picked SAF EPUB into memory with the same byte ceiling. */
    fun readEpubBytes(uri: Uri, sizeBytes: Long = UNKNOWN_SIZE): ByteArray? {
        if (uri.scheme != "content") return null
        if (sizeBytes > MAX_SAF_BYTES) return null
        return try {
            val input = contentResolver.openInputStream(uri) ?: return null
            input.use { stream ->
                val output = ByteArrayOutputStream()
                val buffer = ByteArray(64 * 1024)
                var total = 0L
                while (true) {
                    val read = stream.read(buffer)
                    if (read < 0) break
                    total += read.toLong()
                    if (total > MAX_SAF_BYTES) return null
                    output.write(buffer, 0, read)
                }
                output.toByteArray()
            }
        } catch (_: Exception) {
            null
        }
    }

    private fun queryDocumentMetadata(uri: Uri): DocumentMetadata? {
        var displayName: String? = null
        var sizeBytes = UNKNOWN_SIZE
        try {
            contentResolver.query(
                uri,
                arrayOf(OpenableColumns.DISPLAY_NAME, OpenableColumns.SIZE),
                null,
                null,
                null,
            )?.use { cursor ->
                if (!cursor.moveToFirst()) return null
                val nameIndex = cursor.getColumnIndex(OpenableColumns.DISPLAY_NAME)
                if (nameIndex >= 0 && !cursor.isNull(nameIndex)) {
                    displayName = cursor.getString(nameIndex)
                }
                val sizeIndex = cursor.getColumnIndex(OpenableColumns.SIZE)
                if (sizeIndex >= 0 && !cursor.isNull(sizeIndex)) {
                    val reported = cursor.getLong(sizeIndex)
                    sizeBytes = if (reported >= 0L) reported else UNKNOWN_SIZE
                }
            }
        } catch (_: Exception) {
            return null
        }
        val resolvedName = displayName?.trim()?.takeIf { it.isNotEmpty() }
            ?: uri.lastPathSegment?.substringAfterLast('/')?.trim()?.takeIf { it.isNotEmpty() }
            ?: return null
        return DocumentMetadata(resolvedName, sizeBytes)
    }

    private fun sanitizeCacheName(displayName: String): String? {
        val base = displayName.substringAfterLast('/').substringAfterLast('\\')
        if (base.isEmpty() || base == "." || base == "..") return null
        if (base.any { it.code < 0x20 || it == '/' || it == '\\' || it == '\u0000' }) {
            return null
        }
        if (!base.lowercase().endsWith(".epub")) return null
        return base
    }
}
