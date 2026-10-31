package app.brim.companion

import android.app.Activity
import android.app.PendingIntent
import android.content.Intent
import android.os.Build
import android.os.Bundle
import android.service.quicksettings.Tile
import android.service.quicksettings.TileService
import android.widget.Toast

/** The quick-settings tile "Clipboard to PC". A tile can't read the clipboard, so it opens [ClipActivity]. */
class ClipTile : TileService() {
  override fun onStartListening() {
    qsTile?.apply {
      state = if (Link.has("clip")) Tile.STATE_INACTIVE else Tile.STATE_UNAVAILABLE
      updateTile()
    }
  }

  override fun onClick() {
    val intent = Intent(this, ClipActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
    if (Build.VERSION.SDK_INT >= 34) {
      startActivityAndCollapse(PendingIntent.getActivity(this, 0, intent, PendingIntent.FLAG_IMMUTABLE))
    } else {
      @Suppress("DEPRECATION")
      startActivityAndCollapse(intent)
    }
  }
}

/** Invisible: once it has focus (when Android lets an app read the clipboard), sends it to Brim and closes. */
class ClipActivity : Activity() {
  private var sent = false

  override fun onCreate(savedInstanceState: Bundle?) {
    super.onCreate(savedInstanceState)
    sent = savedInstanceState != null
  }

  override fun onWindowFocusChanged(hasFocus: Boolean) {
    super.onWindowFocusChanged(hasFocus)
    if (!hasFocus || sent) return
    sent = true
    Toast.makeText(this, Clip.send(Clip.current(this)), Toast.LENGTH_SHORT).show()
    finish()
  }
}
