package app.brim.companion

import android.content.Intent
import android.os.Bundle
import android.provider.Settings
import android.widget.Toast
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.Card
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import androidx.core.app.NotificationManagerCompat

/** Pairing (from a scanned `brim://pair` link, or one pasted in), the link's state, and notification access. */
class MainActivity : ComponentActivity() {
  private var access by mutableStateOf(false)
  private var message by mutableStateOf<String?>(null)

  override fun onCreate(savedInstanceState: Bundle?) {
    super.onCreate(savedInstanceState)
    enableEdgeToEdge()
    handle(intent)
    setContent {
      MaterialTheme(colorScheme = if (isSystemInDarkTheme()) darkColorScheme() else lightColorScheme()) {
        Surface(Modifier.fillMaxSize()) { Screen() }
      }
    }
  }

  override fun onNewIntent(intent: Intent) {
    super.onNewIntent(intent)
    handle(intent)
  }

  override fun onResume() {
    super.onResume()
    access = NotificationManagerCompat.getEnabledListenerPackages(this).contains(packageName)
    Link.start(this)
  }

  /** The phone's camera read Brim's QR code and opened its link here. */
  private fun handle(intent: Intent?) {
    val data = intent?.data?.toString() ?: return
    pair(data)
  }

  private fun pair(text: String) {
    val invite = Invite.parse(text)
    if (invite == null) {
      message = "That isn't a pairing code from Brim."
      return
    }
    message = null
    Link.pair(this, invite)
  }

  @Composable
  private fun Screen() {
    var typed by remember { mutableStateOf("") }
    Column(
      Modifier.safeDrawingPadding().padding(20.dp).verticalScroll(rememberScrollState()),
      verticalArrangement = Arrangement.spacedBy(16.dp),
    ) {
      Text("Brim", style = MaterialTheme.typography.headlineMedium)
      Card(Modifier.fillMaxWidth()) {
        Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
          Text(describe(Link.status), style = MaterialTheme.typography.titleMedium)
          message?.let { Text(it, color = MaterialTheme.colorScheme.error) }
          if (Link.status !is Status.NotPaired && Link.status !is Status.Failed) {
            TextButton(onClick = { Link.forget(this@MainActivity) }) { Text("Forget this PC") }
          }
        }
      }

      if (Link.status is Status.Connected) {
        Card(Modifier.fillMaxWidth()) {
          Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Text("Clipboard and files", style = MaterialTheme.typography.titleMedium)
            if (Link.has("clip")) {
              Text("What you copy on the PC lands here. To send this phone's clipboard, use the button, the Clipboard to PC tile, or share text to Send to PC.")
              Button(onClick = { Toast.makeText(this@MainActivity, Clip.send(Clip.current(this@MainActivity)), Toast.LENGTH_SHORT).show() }) { Text("Send clipboard to PC") }
            } else {
              Text("To share the clipboard, turn on Share clipboard in Brim's tray menu, under Phone.")
            }
            if (Link.has("file")) Text("Share files to Send to PC and they land on Brim's shelf.")
          }
        }
      }

      if (!access) {
        Card(Modifier.fillMaxWidth()) {
          Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Text("Let Brim see your notifications", style = MaterialTheme.typography.titleMedium)
            Text("They go only to your paired PC, encrypted, over your Wi-Fi. Nothing goes to the internet.")
            Button(onClick = { startActivity(Intent(Settings.ACTION_NOTIFICATION_LISTENER_SETTINGS)) }) { Text("Open notification access") }
          }
        }
      }

      if (Link.status is Status.NotPaired || Link.status is Status.Failed) {
        Card(Modifier.fillMaxWidth()) {
          Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Text("Pair with your PC", style = MaterialTheme.typography.titleMedium)
            Text("In Brim, open the tray menu and choose Pair a phone…. Point your camera at the code and open the link it finds. Or paste the link here:")
            OutlinedTextField(typed, { typed = it }, Modifier.fillMaxWidth(), placeholder = { Text("brim://pair?…") }, singleLine = true)
            Button(onClick = { pair(typed) }, enabled = typed.isNotBlank()) { Text("Pair") }
          }
        }
      }
    }
  }

  private fun describe(s: Status): String = when (s) {
    Status.NotPaired -> "Not paired"
    is Status.Pairing -> "Pairing with ${s.pc}…"
    is Status.Connecting -> "Looking for ${s.pc}…"
    is Status.Connected -> "Connected to ${s.pc}"
    is Status.Failed -> s.why
  }
}
