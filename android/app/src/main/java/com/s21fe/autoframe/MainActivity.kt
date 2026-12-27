package com.s21fe.autoframe

import android.Manifest
import android.content.ContentValues
import android.content.Intent
import android.content.pm.PackageManager
import android.graphics.Bitmap
import android.graphics.Color
import android.graphics.RectF
import android.hardware.camera2.CameraMetadata
import android.hardware.camera2.CaptureRequest
import android.media.MediaRecorder
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.os.Environment
import android.os.ParcelFileDescriptor
import android.provider.MediaStore
import android.util.Size
import android.view.MotionEvent
import android.view.Surface
import android.view.View
import android.widget.Toast
import androidx.activity.result.contract.ActivityResultContracts
import androidx.annotation.OptIn
import androidx.appcompat.app.AppCompatActivity
import androidx.camera.camera2.interop.Camera2CameraControl
import androidx.camera.camera2.interop.CaptureRequestOptions
import androidx.camera.camera2.interop.ExperimentalCamera2Interop
import androidx.camera.core.Camera
import androidx.camera.core.CameraSelector
import androidx.camera.core.FocusMeteringAction
import androidx.camera.core.ImageAnalysis
import androidx.camera.core.ImageProxy
import androidx.camera.core.Preview
import androidx.camera.lifecycle.ProcessCameraProvider
import androidx.camera.view.PreviewView
import androidx.core.content.ContextCompat
import com.google.android.material.slider.Slider
import com.s21fe.autoframe.databinding.ActivityMainBinding
import java.nio.ByteBuffer
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale
import java.util.concurrent.ExecutorService
import java.util.concurrent.Executors

class MainActivity : AppCompatActivity() {

    private lateinit var binding: ActivityMainBinding
    private lateinit var cameraExecutor: ExecutorService
    private lateinit var nativeFramer: NativeAutoFramer

    private var lensFacing = CameraSelector.LENS_FACING_FRONT
    private var currentMode = FramingMode.PRESENTER
    private val smoothing = 0.72f
    private var autoFrameEnabled = true
    private var hudEnabled = true
    private var isTapTargetLocked = false
    private var isManualFocus = false
    private var manualFocusDistance = 2.0f
    private var boundCamera: Camera? = null

    private var fpsFrameCount = 0
    private var fpsLastTimestampNs = System.nanoTime()
    private var currentFps = 0f

    // Video recording state
    private val recordLock = Any()
    @Volatile private var isRecording = false
    private var mediaRecorder: MediaRecorder? = null
    private var recordSurface: Surface? = null
    private var recordPfd: ParcelFileDescriptor? = null
    private var recordUri: Uri? = null
    private var lastSavedUri: Uri? = null
    private var recordStartMs = 0L

    private val recWidth = 720
    private val recHeight = 1280
    private val recordRgbaBuffer: ByteBuffer = ByteBuffer.allocateDirect(recWidth * recHeight * 4)
    private val recordBitmap: Bitmap = Bitmap.createBitmap(recWidth, recHeight, Bitmap.Config.ARGB_8888)

    private val permissionLauncher = registerForActivityResult(
        ActivityResultContracts.RequestMultiplePermissions()
    ) { perms ->
        if (perms[Manifest.permission.CAMERA] == true) {
            startCamera()
        } else {
            Toast.makeText(this, "Camera permission is required for AI Auto-Framing", Toast.LENGTH_LONG).show()
        }
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        binding = ActivityMainBinding.inflate(layoutInflater)
        setContentView(binding.root)

        cameraExecutor = Executors.newSingleThreadExecutor()
        nativeFramer = NativeAutoFramer(currentMode, smoothing, maxZoom = 2.5f)
        // TextureView ensures virtual PTZ zoom/pan transforms render smoothly on Samsung One UI.
        binding.previewView.implementationMode = PreviewView.ImplementationMode.COMPATIBLE

        setupControls()
        updateModeTabs()

        val needed = listOf(Manifest.permission.CAMERA, Manifest.permission.RECORD_AUDIO)
        val missing = needed.filter {
            ContextCompat.checkSelfPermission(this, it) != PackageManager.PERMISSION_GRANTED
        }
        if (missing.isEmpty()) {
            startCamera()
        } else {
            permissionLauncher.launch(missing.toTypedArray())
        }
    }

    private fun setupControls() {
        binding.btnRecord.setOnClickListener {
            if (isRecording) {
                stopRecording()
            } else {
                startRecording()
            }
        }

        binding.btnGallery.setOnClickListener {
            openGallery()
        }

        binding.btnToggleAutoFrame.setOnClickListener {
            autoFrameEnabled = !autoFrameEnabled
            binding.btnToggleAutoFrame.text = if (autoFrameEnabled) "AUTO: ON" else "AUTO: OFF"
            binding.btnToggleAutoFrame.setTextColor(
                if (autoFrameEnabled) Color.parseColor("#FFD600") else Color.parseColor("#9CA3AF")
            )
            if (!autoFrameEnabled) {
                nativeFramer.reset()
                resetPreviewTransform()
            }
        }

        binding.btnSwitchCamera.setOnClickListener {
            lensFacing = if (lensFacing == CameraSelector.LENS_FACING_FRONT) {
                CameraSelector.LENS_FACING_BACK
            } else {
                CameraSelector.LENS_FACING_FRONT
            }
            isTapTargetLocked = false
            binding.btnUnlockTarget.visibility = View.GONE
            nativeFramer.reset()
            startCamera()
        }

        binding.btnToggleHud.setOnClickListener {
            hudEnabled = !hudEnabled
            binding.btnToggleHud.text = if (hudEnabled) "HUD" else "HUD OFF"
            binding.btnToggleHud.setTextColor(
                if (hudEnabled) Color.WHITE else Color.parseColor("#9CA3AF")
            )
        }

        binding.btnManualFocus.setOnClickListener {
            isManualFocus = !isManualFocus
            binding.btnManualFocus.text = if (isManualFocus) "MF" else "AF"
            binding.btnManualFocus.setTextColor(
                if (isManualFocus) Color.parseColor("#FFD600") else Color.WHITE
            )
            binding.manualFocusContainer.visibility = if (isManualFocus) View.VISIBLE else View.GONE
            applyFocusSettings()
        }

        binding.sliderManualFocus.addOnChangeListener(Slider.OnChangeListener { _, value, _ ->
            manualFocusDistance = value
            if (isManualFocus) {
                applyFocusSettings()
            }
        })

        binding.tabSolo.setOnClickListener { selectMode(FramingMode.SOLO) }
        binding.tabPresenter.setOnClickListener { selectMode(FramingMode.PRESENTER) }
        binding.tabGroup.setOnClickListener { selectMode(FramingMode.GROUP) }

        binding.btnUnlockTarget.setOnClickListener {
            clearTargetLock()
        }

        binding.overlayView.setOnTouchListener { _, event ->
            if (event.action == MotionEvent.ACTION_UP) {
                handleTapToTrackAndFocus(event.x, event.y)
            }
            true
        }
    }

    private fun selectMode(mode: FramingMode) {
        currentMode = mode
        nativeFramer.setConfig(currentMode, smoothing, 2.5f)
        updateModeTabs()
    }

    private fun updateModeTabs() {
        val active = Color.parseColor("#FFD600")
        val inactive = Color.parseColor("#9CA3AF")
        binding.tabSolo.setTextColor(if (currentMode == FramingMode.SOLO) active else inactive)
        binding.tabPresenter.setTextColor(if (currentMode == FramingMode.PRESENTER) active else inactive)
        binding.tabGroup.setTextColor(if (currentMode == FramingMode.GROUP) active else inactive)
    }

    private fun openGallery() {
        try {
            val uri = lastSavedUri
            val intent = if (uri != null) {
                Intent(Intent.ACTION_VIEW).apply {
                    setDataAndType(uri, "video/mp4")
                    addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
                }
            } else {
                Intent(Intent.ACTION_VIEW, MediaStore.Video.Media.EXTERNAL_CONTENT_URI)
            }
            startActivity(intent)
        } catch (_: Exception) {
            Toast.makeText(this, "No Gallery app found to open videos", Toast.LENGTH_SHORT).show()
        }
    }

    private fun clearTargetLock() {
        isTapTargetLocked = false
        nativeFramer.clearTarget()
        binding.btnUnlockTarget.visibility = View.GONE
        Toast.makeText(this, "Auto Tracking active", Toast.LENGTH_SHORT).show()
    }

    private fun handleTapToTrackAndFocus(touchX: Float, touchY: Float) {
        val viewW = binding.previewView.width.toFloat()
        val viewH = binding.previewView.height.toFloat()
        if (viewW <= 0f || viewH <= 0f) return

        val scale = binding.previewView.scaleX.coerceAtLeast(1f)
        val tx = binding.previewView.translationX
        val ty = binding.previewView.translationY

        val unscaledX = (touchX - viewW * 0.5f - tx) / scale + viewW * 0.5f
        val unscaledY = (touchY - viewH * 0.5f - ty) / scale + viewH * 0.5f

        val viewNormX = (unscaledX / viewW).coerceIn(0f, 1f)
        val viewNormY = (unscaledY / viewH).coerceIn(0f, 1f)
        val isFront = lensFacing == CameraSelector.LENS_FACING_FRONT
        val rustNormX = if (isFront) 1f - viewNormX else viewNormX

        nativeFramer.lockTarget(rustNormX, viewNormY)
        isTapTargetLocked = true
        binding.btnUnlockTarget.visibility = View.VISIBLE

        if (!isManualFocus) {
            val factory = binding.previewView.meteringPointFactory
            val point = factory.createPoint(touchX, touchY)
            val action = FocusMeteringAction.Builder(point).build()
            boundCamera?.cameraControl?.startFocusAndMetering(action)
        }
        Toast.makeText(this, "Target locked", Toast.LENGTH_SHORT).show()
    }

    @OptIn(ExperimentalCamera2Interop::class)
    private fun applyFocusSettings() {
        val cam = boundCamera ?: return
        val cam2 = Camera2CameraControl.from(cam.cameraControl)
        val options = if (isManualFocus) {
            CaptureRequestOptions.Builder()
                .setCaptureRequestOption(
                    CaptureRequest.CONTROL_AF_MODE,
                    CameraMetadata.CONTROL_AF_MODE_OFF
                )
                .setCaptureRequestOption(
                    CaptureRequest.LENS_FOCUS_DISTANCE,
                    manualFocusDistance
                )
                .build()
        } else {
            CaptureRequestOptions.Builder()
                .setCaptureRequestOption(
                    CaptureRequest.CONTROL_AF_MODE,
                    CameraMetadata.CONTROL_AF_MODE_CONTINUOUS_VIDEO
                )
                .build()
        }
        cam2.setCaptureRequestOptions(options)
    }

    private fun startCamera() {
        val cameraProviderFuture = ProcessCameraProvider.getInstance(this)
        cameraProviderFuture.addListener({
            val cameraProvider = cameraProviderFuture.get()

            val preview = Preview.Builder()
                .build()
                .also { it.setSurfaceProvider(binding.previewView.surfaceProvider) }

            val imageAnalysis = ImageAnalysis.Builder()
                .setTargetResolution(Size(1280, 720))
                .setBackpressureStrategy(ImageAnalysis.STRATEGY_KEEP_ONLY_LATEST)
                .setOutputImageFormat(ImageAnalysis.OUTPUT_IMAGE_FORMAT_YUV_420_888)
                .build()
                .also { analysis ->
                    analysis.setAnalyzer(cameraExecutor) { image ->
                        analyzeFrame(image)
                    }
                }

            val selector = CameraSelector.Builder()
                .requireLensFacing(lensFacing)
                .build()

            cameraProvider.unbindAll()
            boundCamera = cameraProvider.bindToLifecycle(this, selector, preview, imageAnalysis)
            applyFocusSettings()
        }, ContextCompat.getMainExecutor(this))
    }

    private fun analyzeFrame(image: ImageProxy) {
        try {
            if (image.planes.size < 3) return
            val yPlane = image.planes[0]
            val uPlane = image.planes[1]
            val vPlane = image.planes[2]

            val result = nativeFramer.processYuv420(
                width = image.width,
                height = image.height,
                yBuffer = yPlane.buffer,
                yRowStride = yPlane.rowStride,
                uBuffer = uPlane.buffer,
                vBuffer = vPlane.buffer,
                uvRowStride = uPlane.rowStride,
                uvPixelStride = uPlane.pixelStride,
                rotationDeg = image.imageInfo.rotationDegrees
            )

            updateFps()

            if (result != null) {
                val isFront = lensFacing == CameraSelector.LENS_FACING_FRONT
                binding.overlayView.updateResult(result, isFront, hudEnabled, isTapTargetLocked)

                if (isRecording) {
                    val cropToRecord = if (autoFrameEnabled) result.crop else RectF(0f, 0f, 1f, 1f)
                    writeFrameToRecorder(
                        width = image.width,
                        height = image.height,
                        yBuf = yPlane.buffer,
                        yRowStride = yPlane.rowStride,
                        uBuf = uPlane.buffer,
                        vBuf = vPlane.buffer,
                        uvRowStride = uPlane.rowStride,
                        uvPixelStride = uPlane.pixelStride,
                        rotationDeg = image.imageInfo.rotationDegrees,
                        mirrorX = isFront,
                        crop = cropToRecord
                    )
                }

                runOnUiThread {
                    if (autoFrameEnabled) {
                        applyVirtualPtzTransform(result, isFront)
                    }
                    val status = if (result.trackingLocked) "TRACKING" else "SCANNING"
                    binding.tvTelemetry.text = String.format(
                        Locale.US,
                        "%s · %.1fx · %.0f FPS",
                        status,
                        result.zoom,
                        currentFps
                    )
                    if (isRecording) {
                        val elapsedSec = ((System.currentTimeMillis() - recordStartMs) / 1000L).coerceAtLeast(0L)
                        val mins = elapsedSec / 60
                        val secs = elapsedSec % 60
                        binding.tvRecTimer.text = String.format(Locale.US, "● REC %02d:%02d", mins, secs)
                    }
                }
            }
        } finally {
            image.close()
        }
    }

    private fun startRecording() {
        val hasAudio = ContextCompat.checkSelfPermission(this, Manifest.permission.RECORD_AUDIO) ==
            PackageManager.PERMISSION_GRANTED

        val stamp = SimpleDateFormat("yyyyMMdd_HHmmss", Locale.US).format(Date())
        val fileName = "AutoFrame_$stamp.mp4"

        val values = ContentValues().apply {
            put(MediaStore.Video.Media.DISPLAY_NAME, fileName)
            put(MediaStore.Video.Media.MIME_TYPE, "video/mp4")
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                put(MediaStore.Video.Media.RELATIVE_PATH, "${Environment.DIRECTORY_MOVIES}/AI Based Auto Framing")
                put(MediaStore.Video.Media.IS_PENDING, 1)
            }
        }

        val uri = contentResolver.insert(MediaStore.Video.Media.EXTERNAL_CONTENT_URI, values)
        if (uri == null) {
            Toast.makeText(this, "Could not create video file in Gallery", Toast.LENGTH_SHORT).show()
            return
        }

        try {
            val pfd = contentResolver.openFileDescriptor(uri, "rw")
                ?: throw IllegalStateException("Failed to open output descriptor")

            val recorder = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
                MediaRecorder(this)
            } else {
                @Suppress("DEPRECATION")
                MediaRecorder()
            }

            recorder.apply {
                if (hasAudio) {
                    setAudioSource(MediaRecorder.AudioSource.MIC)
                }
                setVideoSource(MediaRecorder.VideoSource.SURFACE)
                setOutputFormat(MediaRecorder.OutputFormat.MPEG_4)
                setVideoEncoder(MediaRecorder.VideoEncoder.H264)
                setVideoSize(recWidth, recHeight)
                setVideoFrameRate(30)
                setVideoEncodingBitRate(6_000_000)
                if (hasAudio) {
                    setAudioEncoder(MediaRecorder.AudioEncoder.AAC)
                    setAudioEncodingBitRate(128_000)
                    setAudioSamplingRate(44_100)
                }
                setOutputFile(pfd.fileDescriptor)
                prepare()
                start()
            }

            synchronized(recordLock) {
                mediaRecorder = recorder
                recordSurface = recorder.surface
                recordPfd = pfd
                recordUri = uri
                recordStartMs = System.currentTimeMillis()
                isRecording = true
            }

            binding.shutterInner.setBackgroundResource(R.drawable.bg_shutter_stop)
            binding.tvRecordLabel.text = "Stop"
            binding.tvRecTimer.text = "● REC 00:00"
            binding.tvRecTimer.visibility = View.VISIBLE
        } catch (e: Exception) {
            contentResolver.delete(uri, null, null)
            Toast.makeText(this, "Recording failed: ${e.message}", Toast.LENGTH_LONG).show()
        }
    }

    private fun stopRecording() {
        val uriToFinalize: Uri?
        synchronized(recordLock) {
            if (!isRecording) return
            isRecording = false
            uriToFinalize = recordUri
            try {
                mediaRecorder?.stop()
            } catch (_: Exception) {
            }
            try {
                mediaRecorder?.release()
            } catch (_: Exception) {
            }
            try {
                recordPfd?.close()
            } catch (_: Exception) {
            }
            mediaRecorder = null
            recordSurface = null
            recordPfd = null
            recordUri = null
        }

        if (uriToFinalize != null) {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                val done = ContentValues().apply {
                    put(MediaStore.Video.Media.IS_PENDING, 0)
                }
                contentResolver.update(uriToFinalize, done, null, null)
            }
            lastSavedUri = uriToFinalize
        }

        binding.shutterInner.setBackgroundResource(R.drawable.bg_shutter_dot)
        binding.tvRecordLabel.text = "Record"
        binding.tvRecTimer.visibility = View.GONE
        Toast.makeText(this, "Saved to Gallery", Toast.LENGTH_SHORT).show()
    }

    private fun writeFrameToRecorder(
        width: Int,
        height: Int,
        yBuf: ByteBuffer,
        yRowStride: Int,
        uBuf: ByteBuffer,
        vBuf: ByteBuffer,
        uvRowStride: Int,
        uvPixelStride: Int,
        rotationDeg: Int,
        mirrorX: Boolean,
        crop: RectF
    ) {
        recordRgbaBuffer.clear()
        val ok = nativeFramer.renderCroppedRgba(
            width,
            height,
            yBuf,
            yRowStride,
            uBuf,
            vBuf,
            uvRowStride,
            uvPixelStride,
            rotationDeg,
            mirrorX,
            crop,
            recordRgbaBuffer,
            recWidth,
            recHeight
        )
        if (!ok) return

        synchronized(recordLock) {
            if (!isRecording) return
            val surface = recordSurface ?: return
            try {
                recordRgbaBuffer.rewind()
                recordBitmap.copyPixelsFromBuffer(recordRgbaBuffer)
                val canvas = surface.lockCanvas(null)
                canvas.drawBitmap(recordBitmap, 0f, 0f, null)
                surface.unlockCanvasAndPost(canvas)
            } catch (_: Exception) {
            }
        }
    }

    private fun applyVirtualPtzTransform(result: FramingResult, isFront: Boolean) {
        val viewW = binding.previewView.width.toFloat()
        val viewH = binding.previewView.height.toFloat()
        if (viewW <= 0f || viewH <= 0f) return

        val cropCenterX = if (isFront) 1f - result.crop.centerX() else result.crop.centerX()
        val cropCenterY = result.crop.centerY()

        val scale = result.zoom.coerceIn(1.0f, 2.5f)
        val maxTranslateX = viewW * (scale - 1f) * 0.5f
        val maxTranslateY = viewH * (scale - 1f) * 0.5f

        val tx = ((0.5f - cropCenterX) * viewW * scale).coerceIn(-maxTranslateX, maxTranslateX)
        val ty = ((0.5f - cropCenterY) * viewH * scale).coerceIn(-maxTranslateY, maxTranslateY)

        binding.previewView.scaleX = scale
        binding.previewView.scaleY = scale
        binding.previewView.translationX = tx
        binding.previewView.translationY = ty
    }

    private fun resetPreviewTransform() {
        binding.previewView.scaleX = 1f
        binding.previewView.scaleY = 1f
        binding.previewView.translationX = 0f
        binding.previewView.translationY = 0f
    }

    private fun updateFps() {
        fpsFrameCount++
        val now = System.nanoTime()
        val elapsedNs = now - fpsLastTimestampNs
        if (elapsedNs >= 500_000_000L) {
            currentFps = fpsFrameCount * 1_000_000_000f / elapsedNs
            fpsFrameCount = 0
            fpsLastTimestampNs = now
        }
    }

    override fun onDestroy() {
        super.onDestroy()
        if (isRecording) {
            stopRecording()
        }
        cameraExecutor.shutdown()
        nativeFramer.close()
    }
}
