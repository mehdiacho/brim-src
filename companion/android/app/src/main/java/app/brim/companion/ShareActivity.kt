package app.brim.companion

import android.content.Intent
import android.content.res.AssetFileDescriptor
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.provider.OpenableColumns
import android.widget.Toast
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.compose.foundation.background
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.material3.Card
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp

/**
 * "Brim" in the share sheet. Text goes to the PC's clipboard (if Brim's Share clipboard is on);
 * files go to Brim's shelf, with their progress shown here. Leaving this screen doesn't stop them.
 */
class ShareActivity : ComponentActivity() {
  private var problem: String? = null

  override fun onCreate(savedInstanceState: Bundle?) {
    super.onCreate(savedInstanceState)
    val uris = streams(intent)
    if (uris.isEmpty()) {
      val text = intent.getCharSequenceExtra(Intent.EXTRA_TEXT)?.toString()
      Toast.makeText(this, Clip.send(text), Toast.LENGTH_SHORT).show()
      finish()
      return
    }
    problem = when {
      Link.status !is Status.Connected -> "Not connected to your PC. Open Brim on the PC and try again."
      !Link.has("file") -> "This version of Brim can't take files yet. Update Brim on the PC."
      else -> null
    }
    // Open them now, while the share's permission lasts; an open file stays readable after it ends.
    if (problem == null && savedInstanceState == null) Files.send(this, uris.take(MAX_FILES).mapNotNull(::source))
    setContent {
      MaterialTheme(colorScheme = if (isSystemInDarkTheme()) darkColorScheme() else lightColorScheme()) { Sheet() }
    }
  }

  override fun onDestroy() {
    super.onDestroy()
    if (isFinishing) Files.clearFinished()
  }

  private fun streams(intent: Intent): List<Uri> {
    @Suppress("DEPRECATION")
    return when (intent.action) {
      Intent.ACTION_SEND -> listOfNotNull(if (Build.VERSION.SDK_INT >= 33) intent.getParcelableExtra(Intent.EXTRA_STREAM, Uri::class.java) else intent.getParcelableExtra(Intent.EXTRA_STREAM))
      Intent.ACTION_SEND_MULTIPLE -> (if (Build.VERSION.SDK_INT >= 33) intent.getParcelableArrayListExtra(Intent.EXTRA_STREAM, Uri::class.java) else intent.getParcelableArrayListExtra<Uri>(Intent.EXTRA_STREAM)).orEmpty()
      else -> emptyList()
    }
  }

  private fun source(uri: Uri): Source? = runCatching {
    val name = contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use { c ->
      if (c.moveToFirst()) c.getString(0) else null
    } ?: uri.lastPathSegment ?: "file"
    val fd = contentResolver.openAssetFileDescriptor(uri, "r") ?: return null
    val size = if (fd.length == AssetFileDescriptor.UNKNOWN_LENGTH) -1 else fd.length
    Source(name.substringAfterLast('/'), size) { fd.createInputStream() }
  }.getOrNull()

  @Composable
  private fun Sheet() {
    Box(Modifier.fillMaxSize().background(Color.Black.copy(alpha = 0.4f)).safeDrawingPadding().padding(16.dp), contentAlignment = Alignment.BottomCenter) {
      Card(Modifier.fillMaxWidth()) {
        Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
          Text("To your PC's shelf", style = MaterialTheme.typography.titleMedium)
          problem?.let { Text(it, color = MaterialTheme.colorScheme.error) }
          for (f in Files.items) {
            Text(f.name, maxLines = 1, overflow = TextOverflow.Ellipsis)
            when {
              f.error != null -> Text(f.error, color = MaterialTheme.colorScheme.error, style = MaterialTheme.typography.bodySmall)
              f.done -> Text("Sent", style = MaterialTheme.typography.bodySmall)
              f.size > 0 -> LinearProgressIndicator(progress = { (f.sent.toFloat() / f.size).coerceIn(0f, 1f) }, modifier = Modifier.fillMaxWidth())
              else -> LinearProgressIndicator(Modifier.fillMaxWidth())
            }
          }
          val busy = Files.items.any { !it.done && it.error == null }
          TextButton(onClick = { finish() }, modifier = Modifier.align(Alignment.End)) { Text(if (busy) "Hide" else "Done") }
        }
      }
    }
  }

  private companion object {
    /** Files per share; Brim's shelf is for a handful at a time. */
    const val MAX_FILES = 20
  }
}
