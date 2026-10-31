package app.brim.companion

import android.app.Notification
import android.app.PendingIntent
import android.app.RemoteInput
import android.content.BroadcastReceiver
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.drawable.Drawable
import android.graphics.drawable.Icon
import android.media.MediaMetadata
import android.media.session.MediaController
import android.media.session.MediaSessionManager
import android.media.session.PlaybackState
import android.os.BatteryManager
import android.os.Bundle
import android.service.notification.NotificationListenerService
import android.service.notification.StatusBarNotification
import androidx.core.app.NotificationCompat
import org.json.JSONArray
import org.json.JSONObject
import java.io.ByteArrayOutputStream

/**
 * Sees the phone's notifications (once notification access is granted) and keeps the link to Brim
 * running while it does. Nothing leaves the phone except over that encrypted link.
 */
class NotifyService : NotificationListenerService() {
  // Brim's requests arrive on the link's thread.
  private val shown = java.util.concurrent.ConcurrentHashMap<String, StatusBarNotification>()
  private var media: MediaController? = null
  private var lastBattery: Pair<Int, Boolean>? = null

  private val battery = object : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
      val level = intent.getIntExtra(BatteryManager.EXTRA_LEVEL, -1)
      val scale = intent.getIntExtra(BatteryManager.EXTRA_SCALE, 100)
      val status = intent.getIntExtra(BatteryManager.EXTRA_STATUS, -1)
      if (level < 0 || scale <= 0) return
      val now = level * 100 / scale to (status == BatteryManager.BATTERY_STATUS_CHARGING || status == BatteryManager.BATTERY_STATUS_FULL)
      if (now == lastBattery) return
      lastBattery = now
      sendBattery()
    }
  }

  private val sessions = MediaSessionManager.OnActiveSessionsChangedListener { follow(it) }

  private val playback = object : MediaController.Callback() {
    override fun onPlaybackStateChanged(state: PlaybackState?) = sendMedia()
    override fun onMetadataChanged(metadata: MediaMetadata?) = sendMedia()
    override fun onSessionDestroyed() = follow(null)
  }

  override fun onListenerConnected() {
    Link.handler = ::fromBrim
    Link.onConnected = {
      sendBattery()
      sendMedia()
    }
    Sync.load(this)
    Sync.onChanged = ::syncChanged
    registerReceiver(battery, IntentFilter(Intent.ACTION_BATTERY_CHANGED))
    val msm = getSystemService(MediaSessionManager::class.java)
    val me = ComponentName(this, NotifyService::class.java)
    runCatching {
      msm.addOnActiveSessionsChangedListener(sessions, me)
      follow(msm.getActiveSessions(me))
    }
    activeNotifications?.forEach { if (worthSending(it)) shown[it.key] = it }
    Link.start(this)
  }

  override fun onListenerDisconnected() {
    Link.handler = null
    Link.onConnected = null
    Sync.onChanged = null
    runCatching { unregisterReceiver(battery) }
    runCatching { getSystemService(MediaSessionManager::class.java).removeOnActiveSessionsChangedListener(sessions) }
    media?.unregisterCallback(playback)
    media = null
  }

  override fun onNotificationPosted(sbn: StatusBarNotification) {
    if (!worthSending(sbn)) return
    shown[sbn.key] = sbn
    // A chat updating to show the reply just sent isn't news: keep it for actions, don't send it.
    if (lastIsMine(sbn.notification) || !Sync.notifications) return
    Link.send(describe(sbn))
  }

  /** A sync switch changed: what's off is cleared from Brim, what's on is sent again. */
  private fun syncChanged() {
    if (!Sync.notifications) shown.keys.forEach { Link.send(JSONObject().put("t", "removed").put("key", it)) }
    sendMedia()
  }

  /** The newest message in a chat notification is the user's own (a reply from Brim or the phone). */
  private fun lastIsMine(n: Notification): Boolean {
    val style = NotificationCompat.MessagingStyle.extractMessagingStyleFromNotification(n) ?: return false
    val last = style.messages.lastOrNull() ?: return false
    val person = last.person ?: return true
    val me = style.user
    return person.key != null && person.key == me.key || person.name != null && person.name == me.name
  }

  override fun onNotificationRemoved(sbn: StatusBarNotification) {
    if (shown.remove(sbn.key) != null) Link.send(JSONObject().put("t", "removed").put("key", sbn.key))
  }

  /** Ongoing ones (music, navigation, downloads), group summaries, silent ones and this app's own stay on the phone. */
  private fun worthSending(sbn: StatusBarNotification): Boolean {
    val n = sbn.notification
    if (sbn.packageName == packageName || sbn.isOngoing) return false
    if (n.flags and Notification.FLAG_GROUP_SUMMARY != 0) return false
    val ranking = Ranking()
    if (currentRanking?.getRanking(sbn.key, ranking) == true && ranking.isAmbient) return false
    return n.extras.getCharSequence(Notification.EXTRA_TITLE) != null || n.extras.getCharSequence(Notification.EXTRA_TEXT) != null
  }

  private fun describe(sbn: StatusBarNotification): JSONObject {
    val n = sbn.notification
    val extras = n.extras
    val text = extras.getCharSequence(Notification.EXTRA_BIG_TEXT) ?: extras.getCharSequence(Notification.EXTRA_TEXT)
    val actions = n.actions.orEmpty()
    val reply = actions.indexOfFirst { a -> a.remoteInputs?.any { it.allowFreeFormInput } == true }
    return JSONObject()
      .put("t", "notif")
      .put("key", sbn.key)
      .put("pkg", sbn.packageName)
      .put("app", appName(sbn.packageName))
      .put("title", extras.getCharSequence(Notification.EXTRA_TITLE)?.toString().orEmpty())
      .put("text", text?.toString().orEmpty().take(400))
      .put("when", sbn.postTime)
      .put("icon", icon(sbn) ?: "")
      .put("actions", JSONArray(actions.map { it.title?.toString().orEmpty() }))
      .put("reply", reply)
      .put("sticky", n.category == Notification.CATEGORY_CALL || n.category == Notification.CATEGORY_ALARM)
  }

  /** What Brim asks for: dismiss, open, run an action (with a typed reply), or a media button. */
  private fun fromBrim(msg: JSONObject) {
    when (msg.optString("t")) {
      "dismiss" -> {
        val key = msg.optString("key")
        shown.remove(key)
        runCatching { cancelNotification(key) }
      }
      "open" -> shown[msg.optString("key")]?.notification?.contentIntent?.let(::fire)
      "action" -> {
        val sbn = shown[msg.optString("key")] ?: return
        val action = sbn.notification.actions?.getOrNull(msg.optInt("i", -1)) ?: return
        val inputs = action.remoteInputs?.filter { it.allowFreeFormInput }.orEmpty()
        val text = msg.optString("text").take(MAX_REPLY)
        if (inputs.isNotEmpty() && text.isNotBlank()) {
          val fill = Intent()
          RemoteInput.addResultsToIntent(inputs.toTypedArray(), fill, Bundle().apply { inputs.forEach { putCharSequence(it.resultKey, text) } })
          fire(action.actionIntent, fill)
        } else if (inputs.isEmpty()) {
          fire(action.actionIntent)
        }
      }
      "media_cmd" -> media?.transportControls?.let { c ->
        when (msg.optString("c")) {
          "toggle" -> if (media?.playbackState?.state == PlaybackState.STATE_PLAYING) c.pause() else c.play()
          "next" -> c.skipToNext()
          "prev" -> c.skipToPrevious()
        }
      }
    }
  }

  private fun fire(intent: PendingIntent?, fill: Intent? = null) {
    runCatching { intent?.send(this, 0, fill) }
  }

  /** Follow the session that's playing, or else the first one. */
  private fun follow(controllers: List<MediaController>?) {
    val next = controllers?.firstOrNull { it.playbackState?.state == PlaybackState.STATE_PLAYING } ?: controllers?.firstOrNull()
    if (next?.sessionToken == media?.sessionToken) return
    media?.unregisterCallback(playback)
    media = next
    next?.registerCallback(playback)
    sendMedia()
  }

  private fun sendMedia() {
    val c = media
    val meta = c?.metadata
    val state = c?.playbackState
    val msg = JSONObject().put("t", "media")
    // With media sync off, Brim is told nothing is playing.
    if (meta != null && Sync.media) {
      msg.put("title", meta.getString(MediaMetadata.METADATA_KEY_TITLE).orEmpty())
        .put("artist", meta.getString(MediaMetadata.METADATA_KEY_ARTIST).orEmpty())
        .put("album", meta.getString(MediaMetadata.METADATA_KEY_ALBUM).orEmpty())
        .put("playing", state?.state == PlaybackState.STATE_PLAYING)
        .put("pos", (state?.position ?: 0L) / 1000.0)
        .put("dur", meta.getLong(MediaMetadata.METADATA_KEY_DURATION) / 1000.0)
    } else {
      msg.put("title", "")
    }
    Link.send(msg)
  }

  private fun sendBattery() {
    val (level, charging) = lastBattery ?: return
    Link.send(JSONObject().put("t", "battery").put("level", level).put("charging", charging))
  }

  private companion object {
    /** Longest reply passed on, in characters; Brim's own box stops well short of it. */
    const val MAX_REPLY = 4000
  }

  private fun appName(pkg: String): String = runCatching {
    packageManager.getApplicationLabel(packageManager.getApplicationInfo(pkg, 0)).toString()
  }.getOrDefault(pkg)

  /** The sender's picture (a contact's photo) if there is one, else the app's icon, as a 64 px PNG. */
  private fun icon(sbn: StatusBarNotification): String? = runCatching {
    val large: Icon? = sbn.notification.getLargeIcon()
    val drawable: Drawable = large?.loadDrawable(this) ?: packageManager.getApplicationIcon(sbn.packageName)
    val bmp = Bitmap.createBitmap(64, 64, Bitmap.Config.ARGB_8888)
    drawable.setBounds(0, 0, 64, 64)
    drawable.draw(Canvas(bmp))
    val out = ByteArrayOutputStream()
    bmp.compress(Bitmap.CompressFormat.PNG, 100, out)
    Crypto.b64(out.toByteArray())
  }.getOrNull()
}
