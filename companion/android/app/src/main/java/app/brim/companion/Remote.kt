package app.brim.companion

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import org.json.JSONObject

/** One line of a section of Brim's settings, as Brim's settings window shows it. */
sealed interface PcRow {
  data class Group(val label: String) : PcRow
  data class Info(val label: String, val note: String) : PcRow
  data class Switch(val id: Long, val label: String, val note: String, val on: Boolean) : PcRow
  data class Choice(val id: Long, val label: String, val note: String, val options: List<String>, val index: Int) : PcRow
  data class Slider(val id: Long, val label: String, val note: String, val min: Int, val max: Int, val step: Int, val value: Int) : PcRow
}

data class PcSection(val name: String, val rows: List<PcRow>)

/**
 * Brim's settings from the phone (the `settings` cap, Brim's `companion/remote.rs`). The app asks
 * with `settings_get` while its screen shows them; Brim sends them back, and again after every
 * change. A change goes out as `set` and shows once Brim's copy comes back.
 */
object Remote {
  /** Brim's settings as last sent, or null before they arrive (or while offline). */
  var sections: List<PcSection>? by mutableStateOf(null)
    private set

  /** The screen wants them: ask, if the connected Brim offers them. */
  fun open() {
    if (Link.has("settings")) Link.send(JSONObject().put("t", "settings_get"))
  }

  /** A switch's wanted state (1 or 0), a choice's option, or a slider's value. */
  fun set(id: Long, value: Int) {
    if (Link.has("settings")) Link.send(JSONObject().put("t", "set").put("id", id).put("value", value))
  }

  fun fromBrim(msg: JSONObject) {
    sections = parse(msg)
  }

  fun linkLost() {
    sections = null
  }

  /** The sections of a `settings` message. Rows of a kind this app doesn't know are skipped. */
  fun parse(msg: JSONObject): List<PcSection> {
    val sections = msg.optJSONArray("sections") ?: return emptyList()
    return (0 until sections.length()).mapNotNull { i ->
      val s = sections.optJSONObject(i) ?: return@mapNotNull null
      val rows = s.optJSONArray("rows") ?: return@mapNotNull null
      PcSection(s.optString("name"), (0 until rows.length()).mapNotNull { j -> rows.optJSONObject(j)?.let(::row) })
    }
  }

  private fun row(r: JSONObject): PcRow? {
    val label = r.optString("label")
    val note = r.optString("note")
    val id = r.optLong("id", -1)
    val kind = r.optString("k")
    // A control needs its id to be any use.
    if (kind in setOf("switch", "choice", "slider") && id < 0) return null
    return when (kind) {
      "group" -> PcRow.Group(label)
      "info" -> PcRow.Info(label, note)
      "switch" -> PcRow.Switch(id, label, note, r.optBoolean("on"))
      "choice" -> {
        val o = r.optJSONArray("options") ?: return null
        val options = (0 until o.length()).map { o.optString(it) }
        PcRow.Choice(id, label, note, options, r.optInt("index"))
      }
      "slider" -> {
        val min = r.optInt("min")
        val max = r.optInt("max")
        if (max <= min) return null
        PcRow.Slider(id, label, note, min, max, r.optInt("step", 1).coerceAtLeast(1), r.optInt("value").coerceIn(min, max))
      }
      else -> null
    }
  }
}
