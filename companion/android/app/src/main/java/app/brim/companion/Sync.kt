package app.brim.companion

import android.content.Context
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue

/**
 * What this phone sends to the PC, each with its own switch, all on at first. The battery always
 * goes: it's how Brim knows the phone is there. The clipboard's switch is Brim's own (Share
 * clipboard), shown with the PC's settings.
 */
object Sync {
  var notifications by mutableStateOf(true)
    private set
  var media by mutableStateOf(true)
    private set

  /** Run when a switch changes, so the listener can catch Brim up (or clear what it shows). */
  @Volatile var onChanged: (() -> Unit)? = null

  fun load(context: Context) {
    val p = prefs(context)
    notifications = p.getBoolean("notifications", true)
    media = p.getBoolean("media", true)
  }

  fun setNotifications(context: Context, on: Boolean) {
    notifications = on
    prefs(context).edit().putBoolean("notifications", on).apply()
    onChanged?.invoke()
  }

  fun setMedia(context: Context, on: Boolean) {
    media = on
    prefs(context).edit().putBoolean("media", on).apply()
    onChanged?.invoke()
  }

  private fun prefs(context: Context) = context.getSharedPreferences("sync", Context.MODE_PRIVATE)
}
