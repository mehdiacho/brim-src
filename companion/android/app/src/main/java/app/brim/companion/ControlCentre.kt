package app.brim.companion

import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.os.PowerManager
import android.provider.Settings
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.selection.selectable
import androidx.compose.material3.Card
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.RadioButton
import androidx.compose.material3.Slider
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.unit.dp
import kotlin.math.roundToInt

/** Brim's own settings, changed from here (#56). Each section opens on a tap. */
@Composable
fun PcSettingsCard() {
  val connected = Link.status is Status.Connected
  val offered = Link.has("settings")
  // Ask whenever a link that offers them comes up while this shows.
  LaunchedEffect(offered, Link.connection()) { if (offered) Remote.open() }
  Card(Modifier.fillMaxWidth()) {
    Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
      Text("Brim on your PC", style = MaterialTheme.typography.titleMedium)
      val sections = Remote.sections
      when {
        !connected -> Text("Brim's settings show here while the phone is connected.")
        !offered -> Text("Update Brim on the PC to change its settings from here.")
        sections == null -> Text("Getting Brim's settings…")
        else -> {
          var open by rememberSaveable { mutableStateOf<String?>(null) }
          sections.forEach { section ->
            Text(
              (if (open == section.name) "▾ " else "▸ ") + section.name,
              style = MaterialTheme.typography.titleSmall,
              modifier = Modifier.fillMaxWidth().clickable { open = if (open == section.name) null else section.name }.padding(vertical = 8.dp),
            )
            if (open == section.name) section.rows.forEach { PcRowView(it) }
          }
        }
      }
    }
  }
}

@Composable
private fun PcRowView(row: PcRow) {
  when (row) {
    is PcRow.Group -> {
      HorizontalDivider(Modifier.padding(top = 4.dp))
      Text(row.label, style = MaterialTheme.typography.labelLarge, color = MaterialTheme.colorScheme.primary)
    }
    is PcRow.Info -> Labelled(row.label, row.note)
    is PcRow.Switch -> Row(
      Modifier.fillMaxWidth().clickable(role = Role.Switch) { Remote.set(row.id, if (row.on) 0 else 1) },
      verticalAlignment = Alignment.CenterVertically,
    ) {
      Labelled(row.label, row.note, Modifier.weight(1f))
      Switch(row.on, { Remote.set(row.id, if (it) 1 else 0) })
    }
    is PcRow.Choice -> Column {
      Labelled(row.label, row.note)
      row.options.forEachIndexed { k, option ->
        Row(
          Modifier.fillMaxWidth().selectable(k == row.index, role = Role.RadioButton) { Remote.set(row.id, k) },
          verticalAlignment = Alignment.CenterVertically,
        ) {
          RadioButton(k == row.index, null)
          Text(option)
        }
      }
    }
    is PcRow.Slider -> Column {
      // Follows the finger, then sends once on release; Brim's copy takes over when it comes back.
      var dragging by remember(row) { mutableFloatStateOf(row.value.toFloat()) }
      Labelled(row.label, "${row.note} · ${dragging.roundToInt()}")
      val stops = (row.max - row.min) / row.step
      Slider(
        dragging,
        { dragging = it },
        valueRange = row.min.toFloat()..row.max.toFloat(),
        steps = (stops - 1).coerceAtLeast(0),
        onValueChangeFinished = { Remote.set(row.id, dragging.roundToInt()) },
      )
    }
  }
}

@Composable
private fun Labelled(label: String, note: String, modifier: Modifier = Modifier) {
  Column(modifier.padding(vertical = 4.dp)) {
    Text(label)
    if (note.isNotBlank()) Text(note, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
  }
}

/** What this phone sends to the PC. */
@Composable
fun SyncCard(context: Context) {
  Card(Modifier.fillMaxWidth()) {
    Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
      Text("This phone sends", style = MaterialTheme.typography.titleMedium)
      SwitchRow("Notifications", "Shown in Brim's notch, with replies", Sync.notifications) { Sync.setNotifications(context, it) }
      SwitchRow("Now playing", "Music from the phone when the PC plays none", Sync.media) { Sync.setMedia(context, it) }
      Labelled("Battery", "Always sent, so Brim knows the phone is there")
      Labelled("Clipboard", "Brim's Share clipboard, under Phone in Brim's settings")
    }
  }
}

@Composable
private fun SwitchRow(label: String, note: String, on: Boolean, set: (Boolean) -> Unit) {
  Row(Modifier.fillMaxWidth().clickable(role = Role.Switch) { set(!on) }, verticalAlignment = Alignment.CenterVertically) {
    Labelled(label, note, Modifier.weight(1f))
    Switch(on, set)
  }
}

/**
 * What Android has to allow, each as a switch that opens Android's own page for it: an app can't
 * grant or revoke these itself, and none of them needs developer options (#58).
 */
@Composable
fun PermissionsCard(context: Context, access: Boolean, unrestricted: Boolean) {
  Card(Modifier.fillMaxWidth()) {
    Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
      Text("Permissions", style = MaterialTheme.typography.titleMedium)
      SwitchRow(
        "Notification access",
        if (access) "Notifications go only to your paired PC, encrypted, over your Wi-Fi" else "Needed to show your notifications and music in Brim",
        access,
      ) { context.startActivity(Permissions.accessPage(context)) }
      if (!access && Permissions.mayBeRestricted(context)) {
        Text(
          "If the switch there is greyed out: open App info, tap ⋮ and choose Allow restricted settings, then come back. Android asks this of apps installed outside the Play Store.",
          style = MaterialTheme.typography.bodySmall,
        )
        TextButton(onClick = { context.startActivity(Permissions.appInfo(context)) }) { Text("Open App info") }
      }
      SwitchRow(
        "Run in the background",
        if (unrestricted) "Android won't pause the link to save battery" else "Some phones pause the link to save battery; this stops that",
        unrestricted,
      ) { context.startActivity(Intent(Settings.ACTION_IGNORE_BATTERY_OPTIMIZATION_SETTINGS)) }
      Labelled("Screen capture and remote control", "Asked for when screen mirroring arrives, not before")
    }
  }
}

object Permissions {
  fun hasAccess(context: Context): Boolean =
    androidx.core.app.NotificationManagerCompat.getEnabledListenerPackages(context).contains(context.packageName)

  fun unrestricted(context: Context): Boolean =
    context.getSystemService(PowerManager::class.java)?.isIgnoringBatteryOptimizations(context.packageName) == true

  /** This app's own switch on Android 11+, or the list before that. */
  fun accessPage(context: Context): Intent =
    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
      Intent(Settings.ACTION_NOTIFICATION_LISTENER_DETAIL_SETTINGS)
        .putExtra(Settings.EXTRA_NOTIFICATION_LISTENER_COMPONENT_NAME, ComponentName(context, NotifyService::class.java).flattenToString())
    } else {
      Intent(Settings.ACTION_NOTIFICATION_LISTENER_SETTINGS)
    }

  fun appInfo(context: Context): Intent =
    Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, Uri.fromParts("package", context.packageName, null))

  /** Android 13+ keeps notification access from apps a store didn't install until the user allows it. */
  fun mayBeRestricted(context: Context): Boolean {
    if (Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU) return false
    val installer = runCatching { context.packageManager.getInstallSourceInfo(context.packageName).installingPackageName }.getOrNull()
    return installer != "com.android.vending"
  }
}
