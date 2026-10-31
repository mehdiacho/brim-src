package app.brim.companion

import android.content.ClipData
import android.content.ClipDescription
import android.content.ClipboardManager
import android.content.Context
import android.os.Build
import android.os.Handler
import android.os.Looper
import org.json.JSONObject

/**
 * The shared clipboard, phone side. Brim's "Share clipboard" switch is the one opt-in: Brim lists
 * `clip` in its caps only while it's on, and only then does either side send `clip`.
 *
 * Android 10+ lets an app read the clipboard only while it's in front, so the phone sends its
 * clipboard when asked (the share sheet, the quick-settings tile, the app's button), never by
 * itself. Text the phone marks sensitive (a copied password) stays on the phone.
 */
object Clip {
  /** Text from Brim onto the phone's clipboard. Brim never sends what Windows marks private. */
  fun fromBrim(context: Context, msg: JSONObject) {
    if (!Link.has("clip")) return
    val text = Wire.clipText(msg.optString("text")) ?: return
    val app = context.applicationContext
    Handler(Looper.getMainLooper()).post {
      runCatching { app.getSystemService(ClipboardManager::class.java).setPrimaryClip(ClipData.newPlainText("From your PC", text)) }
    }
  }

  /** The phone's clipboard text, read while an activity of ours has focus; null if none or sensitive. */
  fun current(context: Context): String? {
    val clip = context.getSystemService(ClipboardManager::class.java)?.primaryClip ?: return null
    if (Build.VERSION.SDK_INT >= 33 && clip.description.extras?.getBoolean(ClipDescription.EXTRA_IS_SENSITIVE) == true) return null
    if (clip.itemCount == 0) return null
    return clip.getItemAt(0).coerceToText(context)?.toString()
  }

  /** Send [text] to Brim's clipboard. Returns what to tell the user. */
  fun send(text: String?): String {
    if (Link.status !is Status.Connected) return "Not connected to your PC"
    if (!Link.has("clip")) return "Turn on Share clipboard in Brim's tray menu first"
    val t = text?.let(Wire::clipText) ?: return "Nothing to send (or it's marked private)"
    Link.send(JSONObject().put("t", "clip").put("text", t))
    return "Copied to your PC"
  }
}
