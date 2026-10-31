package app.brim.companion

import android.Manifest
import android.annotation.SuppressLint
import android.app.Activity
import android.content.Intent
import android.content.pm.PackageManager
import android.graphics.Color
import android.graphics.ImageFormat
import android.graphics.Matrix
import android.graphics.SurfaceTexture
import android.hardware.camera2.CameraCaptureSession
import android.hardware.camera2.CameraCharacteristics
import android.hardware.camera2.CameraDevice
import android.hardware.camera2.CameraManager
import android.hardware.camera2.CaptureRequest
import android.hardware.camera2.params.OutputConfiguration
import android.hardware.camera2.params.SessionConfiguration
import android.media.ImageReader
import android.os.Bundle
import android.os.Handler
import android.os.HandlerThread
import android.util.Size
import android.view.Gravity
import android.view.Surface
import android.view.TextureView
import android.view.ViewGroup.LayoutParams.MATCH_PARENT
import android.view.ViewGroup.LayoutParams.WRAP_CONTENT
import android.widget.Button
import android.widget.FrameLayout
import android.widget.LinearLayout
import android.widget.TextView
import androidx.activity.ComponentActivity
import androidx.activity.result.contract.ActivityResultContract
import androidx.activity.result.contract.ActivityResultContracts
import androidx.core.content.ContextCompat
import com.google.android.gms.tasks.Tasks
import com.google.mlkit.vision.barcode.BarcodeScannerOptions
import com.google.mlkit.vision.barcode.BarcodeScanning
import com.google.mlkit.vision.barcode.common.Barcode
import com.google.mlkit.vision.common.InputImage
import java.util.concurrent.atomic.AtomicBoolean
import kotlin.math.abs
import kotlin.math.max

/** Reads a QR code from one camera frame's brightness (a byte a pixel, rows packed), or null. */
fun interface QrDecoder {
  fun decode(luma: ByteArray, width: Int, height: Int): String?
}

/** ML Kit's barcode reader with its model bundled in the app, so it needs no Play services (#49). */
object MlKitQr : QrDecoder {
  private val scanner by lazy { BarcodeScanning.getClient(BarcodeScannerOptions.Builder().setBarcodeFormats(Barcode.FORMAT_QR_CODE).build()) }

  /** Runs on the camera's thread, so it can wait for ML Kit's answer. */
  override fun decode(luma: ByteArray, width: Int, height: Int): String? {
    // NV21 is the brightness then the colour at a quarter size; grey colour is all a QR code needs.
    val nv21 = luma.copyOf(width * height * 3 / 2)
    nv21.fill(128.toByte(), width * height, nv21.size)
    val image = InputImage.fromByteArray(nv21, width, height, 0, InputImage.IMAGE_FORMAT_NV21)
    return Tasks.await(scanner.process(image)).firstNotNullOfOrNull { it.rawValue }
  }
}

/**
 * "Scan the code on your PC" (#64): the camera, through Android's own permission prompt, until it
 * sees Brim's pairing code, which goes back to [MainActivity] for pairing. The camera is the
 * framework's Camera2, so the only library this needs is the decoder in [decoder]: ML Kit (#49).
 */
class ScanActivity : ComponentActivity() {
  companion object {
    /** What reads the codes; null hides the Scan button. */
    var decoder: QrDecoder? = MlKitQr

    const val EXTRA_LINK = "link"
    const val EXTRA_WHY = "why"
    /** Frames go to the decoder at about this size: big enough for a code across a room. */
    private val WANT = Size(1280, 720)
  }

  /** Start a scan; the result is the `brim://pair` link, or why there isn't one (null if just closed). */
  class Contract : ActivityResultContract<Unit, Result>() {
    override fun createIntent(context: android.content.Context, input: Unit) = Intent(context, ScanActivity::class.java)
    override fun parseResult(resultCode: Int, intent: Intent?) = Result(intent?.getStringExtra(EXTRA_LINK), intent?.getStringExtra(EXTRA_WHY))
  }

  data class Result(val link: String?, val why: String?)

  private lateinit var preview: TextureView
  private lateinit var hint: TextView
  private var thread: HandlerThread? = null
  private var handler: Handler? = null
  private var camera: CameraDevice? = null
  private var session: CameraCaptureSession? = null
  private var reader: ImageReader? = null
  private val busy = AtomicBoolean(false)
  @Volatile private var done = false
  private var asked = false

  private val ask = registerForActivityResult(ActivityResultContracts.RequestPermission()) { granted ->
    if (granted) start() else finishWith(null, "Brim needs the camera to read the code. You can also open the link with your phone's camera app, or paste it in.")
  }

  override fun onCreate(savedInstanceState: Bundle?) {
    super.onCreate(savedInstanceState)
    preview = TextureView(this)
    hint = TextView(this).apply {
      text = "Point the camera at the code in Brim's Pair a phone window."
      setTextColor(Color.WHITE)
      textSize = 16f
      gravity = Gravity.CENTER
    }
    val cancel = Button(this).apply {
      text = "Cancel"
      setOnClickListener { finishWith(null, null) }
    }
    val bottom = LinearLayout(this).apply {
      orientation = LinearLayout.VERTICAL
      gravity = Gravity.CENTER_HORIZONTAL
      setBackgroundColor(0x99000000.toInt())
      setPadding(48, 32, 48, 96)
      addView(hint, LinearLayout.LayoutParams(MATCH_PARENT, WRAP_CONTENT))
      addView(cancel, LinearLayout.LayoutParams(WRAP_CONTENT, WRAP_CONTENT).apply { topMargin = 24 })
    }
    setContentView(FrameLayout(this).apply {
      setBackgroundColor(Color.BLACK)
      addView(preview, FrameLayout.LayoutParams(MATCH_PARENT, MATCH_PARENT))
      addView(bottom, FrameLayout.LayoutParams(MATCH_PARENT, WRAP_CONTENT, Gravity.BOTTOM))
    })
  }

  override fun onResume() {
    super.onResume()
    when {
      done -> {}
      decoder == null -> finishWith(null, "This version of Brim can't scan codes yet. Open the link with your phone's camera app, or paste it in.")
      ContextCompat.checkSelfPermission(this, Manifest.permission.CAMERA) == PackageManager.PERMISSION_GRANTED -> start()
      // Android's own prompt, once per visit; its answer comes back to [ask].
      !asked -> {
        asked = true
        ask.launch(Manifest.permission.CAMERA)
      }
    }
  }

  override fun onPause() {
    stop()
    super.onPause()
  }

  private fun finishWith(link: String?, why: String?) {
    done = true
    setResult(if (link != null) Activity.RESULT_OK else Activity.RESULT_CANCELED, Intent().putExtra(EXTRA_LINK, link).putExtra(EXTRA_WHY, why))
    finish()
  }

  /** Open the camera once the preview has a surface. */
  private fun start() {
    if (camera != null || done) return
    if (preview.isAvailable) open() else preview.surfaceTextureListener = object : TextureView.SurfaceTextureListener {
      override fun onSurfaceTextureAvailable(s: SurfaceTexture, w: Int, h: Int) = open()
      override fun onSurfaceTextureSizeChanged(s: SurfaceTexture, w: Int, h: Int) {}
      override fun onSurfaceTextureDestroyed(s: SurfaceTexture) = true
      override fun onSurfaceTextureUpdated(s: SurfaceTexture) {}
    }
  }

  @SuppressLint("MissingPermission") // checked in onResume
  private fun open() {
    if (camera != null || done) return
    val manager = getSystemService(CameraManager::class.java)
    val id = manager.cameraIdList.firstOrNull { manager.getCameraCharacteristics(it).get(CameraCharacteristics.LENS_FACING) == CameraCharacteristics.LENS_FACING_BACK }
      ?: manager.cameraIdList.firstOrNull()
      ?: return finishWith(null, "This phone has no camera Brim can use. Paste the link instead.")
    val sizes = manager.getCameraCharacteristics(id).get(CameraCharacteristics.SCALER_STREAM_CONFIGURATION_MAP)?.getOutputSizes(ImageFormat.YUV_420_888).orEmpty()
    val size = sizes.minByOrNull { abs(it.width * it.height - WANT.width * WANT.height) } ?: WANT
    val t = HandlerThread("brim-scan").apply { start() }
    thread = t
    handler = Handler(t.looper)
    fit(size)
    manager.openCamera(id, object : CameraDevice.StateCallback() {
      override fun onOpened(device: CameraDevice) {
        camera = device
        stream(device, size)
      }
      override fun onDisconnected(device: CameraDevice) = device.close()
      override fun onError(device: CameraDevice, error: Int) {
        device.close()
        runOnUiThread { finishWith(null, "The camera couldn't be opened. Paste the link instead.") }
      }
    }, handler)
  }

  /** The preview and the decoder's frames, in one session. */
  private fun stream(device: CameraDevice, size: Size) {
    val texture = preview.surfaceTexture ?: return
    texture.setDefaultBufferSize(size.width, size.height)
    val shown = Surface(texture)
    val frames = ImageReader.newInstance(size.width, size.height, ImageFormat.YUV_420_888, 2)
    reader = frames
    frames.setOnImageAvailableListener({ r -> read(r) }, handler)
    val request = device.createCaptureRequest(CameraDevice.TEMPLATE_PREVIEW).apply {
      addTarget(shown)
      addTarget(frames.surface)
      set(CaptureRequest.CONTROL_AF_MODE, CaptureRequest.CONTROL_AF_MODE_CONTINUOUS_PICTURE)
    }.build()
    val outputs = listOf(OutputConfiguration(shown), OutputConfiguration(frames.surface))
    device.createCaptureSession(SessionConfiguration(SessionConfiguration.SESSION_REGULAR, outputs, { handler!!.post(it) }, object : CameraCaptureSession.StateCallback() {
      override fun onConfigured(s: CameraCaptureSession) {
        session = s
        runCatching { s.setRepeatingRequest(request, null, handler) }
      }
      override fun onConfigureFailed(s: CameraCaptureSession) {
        runOnUiThread { finishWith(null, "The camera couldn't start. Paste the link instead.") }
      }
    }))
  }

  /** One frame: its brightness to the decoder, skipped while the last one is still being read. */
  private fun read(r: ImageReader) {
    val image = r.acquireLatestImage() ?: return
    if (done || !busy.compareAndSet(false, true)) {
      image.close()
      return
    }
    val plane = image.planes[0]
    val w = image.width
    val h = image.height
    val luma = ByteArray(w * h)
    val buf = plane.buffer
    for (y in 0 until h) {
      buf.position(y * plane.rowStride)
      buf.get(luma, y * w, w)
    }
    image.close()
    val text = runCatching { decoder?.decode(luma, w, h) }.getOrNull()
    busy.set(false)
    if (text == null || done) return
    runOnUiThread {
      if (Invite.parse(text) != null) finishWith(text, null)
      else hint.text = "That code isn't from Brim. Point the camera at the code in Brim's Pair a phone window."
    }
  }

  /** Fill the screen with the preview, cropped rather than stretched. */
  private fun fit(size: Size) {
    val vw = preview.width.toFloat()
    val vh = preview.height.toFloat()
    if (vw == 0f || vh == 0f) return
    // The app is portrait and camera sensors are landscape, so the frame arrives on its side.
    val (pw, ph) = size.height.toFloat() to size.width.toFloat()
    val scale = max(vw / pw, vh / ph)
    preview.setTransform(Matrix().apply { setScale(pw * scale / vw, ph * scale / vh, vw / 2, vh / 2) })
  }

  private fun stop() {
    runCatching { session?.close() }
    runCatching { camera?.close() }
    runCatching { reader?.close() }
    session = null
    camera = null
    reader = null
    thread?.quitSafely()
    thread = null
    handler = null
  }
}
