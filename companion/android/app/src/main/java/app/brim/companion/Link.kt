package app.brim.companion

import android.content.Context
import android.net.nsd.NsdManager
import android.net.nsd.NsdServiceInfo
import android.os.Build
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import org.json.JSONObject
import java.io.DataInputStream
import java.io.DataOutputStream
import java.io.IOException
import java.net.InetSocketAddress
import java.net.Socket
import java.security.KeyPair
import java.util.concurrent.CountDownLatch
import java.util.concurrent.LinkedBlockingQueue
import java.util.concurrent.TimeUnit

/** How the link stands, for the app's screen. */
sealed interface Status {
  data object NotPaired : Status
  data class Pairing(val pc: String) : Status
  data class Connecting(val pc: String) : Status
  data class Connected(val pc: String) : Status
  data class Failed(val why: String) : Status
}

/**
 * The one link to Brim: pairs with an invite, then keeps a connection open, reconnecting when it
 * drops. Messages from Brim go to [handler]; [send] queues one for Brim (dropped while offline).
 */
object Link {
  private const val MAX_FRAME = 1 shl 20
  private const val PING_MS = 30_000L
  private val PING = """{"t":"ping"}""".toByteArray()

  var status: Status by mutableStateOf(Status.NotPaired)
    private set

  /** The stage-2 features the connected Brim takes ("clip" only while its Share clipboard is on). */
  var brimCaps: Set<String> by mutableStateOf(emptySet())
    private set

  /** Whether this phone is the PC's primary and how many phones it has; null until Brim says. */
  var primary: Wire.Primary? by mutableStateOf(null)
    private set

  /** The notification listener, when it's running: it answers Brim's dismiss, open and action. */
  @Volatile var handler: ((JSONObject) -> Unit)? = null

  /** Run when a connection opens, so the listener can send the battery and now playing. */
  @Volatile var onConnected: (() -> Unit)? = null

  private var thread: Thread? = null
  private var socket: Socket? = null
  private var outbox = LinkedBlockingQueue<ByteArray>()
  /** Counts connections, so a file sender notices when the one it started on has gone. */
  @Volatile private var generation = 0
  @Volatile private var invite: Invite? = null
  @Volatile private var stopped = false

  /** Start (or keep) the link, if the phone is paired or [invite] is set. */
  @Synchronized
  fun start(context: Context) {
    val app = context.applicationContext
    if (thread?.isAlive == true) return
    val store = Store(app)
    if (store.paired() == null && invite == null) {
      status = Status.NotPaired
      return
    }
    stopped = false
    thread = Thread({ run(app, store) }, "brim-link").apply { isDaemon = true; start() }
  }

  /** Pair with a scanned or pasted invite; the link carries on from that connection. */
  fun pair(context: Context, invite: Invite) {
    stop()
    this.invite = invite
    status = Status.Pairing(invite.name)
    start(context)
  }

  fun forget(context: Context) {
    stop()
    invite = null
    Store(context).forget()
    status = Status.NotPaired
  }

  @Synchronized
  fun stop() {
    stopped = true
    runCatching { socket?.close() }
    thread?.interrupt()
    thread = null
  }

  fun send(msg: JSONObject) {
    if (status is Status.Connected) outbox.offer(msg.toString().toByteArray())
  }

  /** Ask Brim to make this phone its primary one; Brim answers with `primary`. */
  fun makePrimary() {
    if (has("primary")) send(Wire.makePrimary())
  }

  /** Whether the connected Brim takes [cap]. */
  fun has(cap: String): Boolean = status is Status.Connected && cap in brimCaps

  /** The current connection, for [sendChunk]; 0 while offline. */
  fun connection(): Int = if (status is Status.Connected) generation else 0

  /**
   * Queue a binary frame on connection [gen], waiting while a few are already queued so a large
   * file never sits in memory. False once that connection has gone.
   */
  fun sendChunk(gen: Int, frame: ByteArray): Boolean {
    while (outbox.size >= 8) {
      if (generation != gen || status !is Status.Connected) return false
      Thread.sleep(5)
    }
    if (generation != gen || status !is Status.Connected) return false
    outbox.offer(frame)
    return true
  }

  private fun run(context: Context, store: Store) {
    val me = store.identity()
    var wait = 1_000L
    while (!stopped) {
      val pairing = invite
      val paired = store.paired()
      val pc = pairing?.name ?: paired?.name ?: break
      status = if (pairing != null) Status.Pairing(pc) else Status.Connecting(pc)
      val hosts = pairing?.hosts ?: paired!!.hosts
      val port = pairing?.port ?: paired!!.port
      var reached = false
      // The addresses it had, then (if none answers) wherever its mDNS record says it is now.
      val candidates = sequence {
        yieldAll(hosts)
        if (paired != null) discover(context, paired)?.takeIf { it !in hosts }?.let { yield(it) }
      }
      for (host in candidates) {
        if (stopped) break
        try {
          session(context, store, me, host, port, pairing, paired)
          reached = true
          wait = 1_000L
          break
        } catch (e: Refused) {
          // Brim turned the invite down. A refused resume is only retried: something else may
          // have the PC's old address, so it's no reason to drop the pairing.
          invite = null
          status = Status.Failed(e.message ?: "Brim refused the pairing")
          return
        } catch (e: IOException) {
          if (stopped) return
        }
      }
      if (pairing != null && !reached) {
        invite = null
        status = Status.Failed("Couldn't reach $pc. Is the phone on the same Wi-Fi?")
        return
      }
      status = Status.Connecting(pc)
      try { Thread.sleep(wait) } catch (_: InterruptedException) { return }
      wait = (wait * 2).coerceAtMost(60_000L)
    }
  }

  private class Refused(why: String) : IOException(why)

  /** One connection: the handshake, then frames until it drops. */
  private fun session(context: Context, store: Store, me: KeyPair, host: String, port: Int, invite: Invite?, paired: Paired?) {
    val brim = invite?.brim ?: paired!!.brim
    val psk = invite?.secret ?: paired!!.pairKey
    val s = Socket()
    socket = s
    s.use {
      s.connect(InetSocketAddress(host, port), 5_000)
      s.tcpNoDelay = true
      s.soTimeout = 10_000
      val input = DataInputStream(s.getInputStream().buffered())
      val output = DataOutputStream(s.getOutputStream().buffered())
      val id = Crypto.raw(me.public)
      val e = Crypto.generate()
      val ePub = Crypto.raw(e.public)
      val hello = JSONObject().put("v", 1).put("mode", if (invite != null) "pair" else "resume").put("id", Crypto.b64(id)).put("e", Crypto.b64(ePub))
      write(output, hello.toString().toByteArray())
      val reply = try {
        JSONObject(String(read(input)))
      } catch (e: IOException) {
        if (invite != null) throw Refused("The code has expired. Pair again from Brim.") else throw e
      }
      val f = Crypto.unb64(reply.optString("e"))?.takeIf { it.size == 64 } ?: throw IOException("bad reply")

      // The same as Brim's `serve`: ephemeral–ephemeral, ephemeral–Brim, phone–ephemeral.
      val ikm = Crypto.agree(e.private, f) + Crypto.agree(e.private, brim) + Crypto.agree(me.private, f)
      val th = Crypto.sha256("brim-companion/1".toByteArray(), id, ePub, brim, f)
      val okm = Crypto.hkdf(psk, ikm, th, 96)
      val up = Seal(okm.copyOfRange(0, 32))
      val down = Seal(okm.copyOfRange(32, 64))
      val first = JSONObject().put("t", "hello").put("name", deviceName(context)).put("model", Build.MODEL).put("v", Wire.VERSION).put("caps", org.json.JSONArray(Wire.CAPS))
      write(output, up.seal(first.toString().toByteArray()))
      val welcome = try {
        JSONObject(String(down.open(read(input))))
      } catch (e: Exception) {
        if (invite != null) throw Refused("The code didn't match. Pair again from Brim.") else throw IOException(e)
      }
      if (welcome.optString("t") != "welcome") throw IOException("expected welcome")
      val pc = welcome.optString("name").ifBlank { invite?.name ?: paired!!.name }
      if (invite != null) {
        store.save(Paired(invite.hosts.sortedBy { it != host }, invite.port, brim, okm.copyOfRange(64, 96), pc))
        this.invite = null
      } else if (paired!!.hosts.first() != host || paired.name != pc) {
        store.save(paired.copy(hosts = (listOf(host) + paired.hosts).distinct().take(4), name = pc))
      }

      outbox = LinkedBlockingQueue()
      generation++
      brimCaps = Wire.caps(welcome)
      status = Status.Connected(pc)
      val queue = outbox
      val writer = Thread({
        try {
          while (true) {
            val msg = queue.poll(PING_MS, TimeUnit.MILLISECONDS) ?: PING
            write(output, up.seal(msg))
          }
        } catch (_: Exception) {
          runCatching { s.close() }
        }
      }, "brim-link-send").apply { isDaemon = true; start() }
      onConnected?.invoke()
      try {
        s.soTimeout = 75_000
        while (true) {
          val msg = JSONObject(String(down.open(read(input))))
          when (msg.optString("t")) {
            "pong" -> {}
            "caps" -> brimCaps = Wire.caps(msg)
            "primary" -> primary = Wire.primary(msg)
            "file_ok", "file_no", "file_done" -> Files.fromBrim(msg)
            "clip" -> Clip.fromBrim(context, msg)
            "settings" -> Remote.fromBrim(msg)
            else -> handler?.invoke(msg)
          }
        }
      } catch (e: Exception) {
        writer.interrupt()
        generation++
        brimCaps = emptySet()
        primary = null
        Files.linkLost()
        Remote.linkLost()
        if (e is IOException) throw e
        throw IOException(e)
      }
    }
  }

  private fun read(input: DataInputStream): ByteArray {
    val len = input.readInt()
    if (len < 0 || len > MAX_FRAME) throw IOException("frame too big")
    return ByteArray(len).also { input.readFully(it) }
  }

  private fun write(output: DataOutputStream, data: ByteArray) = synchronized(output) {
    output.writeInt(data.size)
    output.write(data)
    output.flush()
  }

  /** Brim's `_brim._tcp` record with the paired PC's fingerprint, if it answers within a few seconds. */
  private fun discover(context: Context, paired: Paired): String? {
    val nsd = context.getSystemService(NsdManager::class.java) ?: return null
    val done = CountDownLatch(1)
    var found: String? = null
    val listener = object : NsdManager.DiscoveryListener {
      override fun onServiceFound(info: NsdServiceInfo) {
        @Suppress("DEPRECATION")
        nsd.resolveService(info, object : NsdManager.ResolveListener {
          override fun onServiceResolved(r: NsdServiceInfo) {
            val id = r.attributes["id"]?.let { String(it) }
            if (id == paired.fingerprint) {
              @Suppress("DEPRECATION")
              found = r.host?.hostAddress
              done.countDown()
            }
          }
          override fun onResolveFailed(info: NsdServiceInfo, error: Int) {}
        })
      }
      override fun onDiscoveryStarted(type: String) {}
      override fun onDiscoveryStopped(type: String) {}
      override fun onServiceLost(info: NsdServiceInfo) {}
      override fun onStartDiscoveryFailed(type: String, error: Int) { done.countDown() }
      override fun onStopDiscoveryFailed(type: String, error: Int) {}
    }
    return try {
      nsd.discoverServices("_brim._tcp", NsdManager.PROTOCOL_DNS_SD, listener)
      done.await(6, TimeUnit.SECONDS)
      found
    } catch (_: Exception) {
      null
    } finally {
      runCatching { nsd.stopServiceDiscovery(listener) }
    }
  }

  private fun deviceName(context: Context): String =
    android.provider.Settings.Global.getString(context.contentResolver, android.provider.Settings.Global.DEVICE_NAME)
      ?: Build.MODEL
}
