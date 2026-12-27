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
import androidx.camera.core.AspectRatio
import androidx.camera.core.Camera
import androidx.camera.core.CameraSelector
import androidx.camera.core.ExperimentalGetImage
import androidx.camera.core.FocusMeteringAction
import androidx.camera.core.ImageAnalysis
import androidx.camera.core.ImageProxy
import androidx.camera.core.Preview
import androidx.camera.core.resolutionselector.AspectRatioStrategy
import androidx.camera.core.resolutionselector.ResolutionSelector
import androidx.camera.core.resolutionselector.ResolutionStrategy
import androidx.camera.lifecycle.ProcessCameraProvider
import androidx.camera.view.PreviewView
import androidx.constraintlayout.widget.ConstraintLayout
import androidx.core.content.ContextCompat
import com.google.android.material.slider.Slider
import com.google.mlkit.vision.common.InputImage
import com.google.mlkit.vision.face.FaceDetection
import com.google.mlkit.vision.face.FaceDetector
import com.google.mlkit.vision.face.FaceDetectorOptions
import com.s21fe.autoframe.databinding.ActivityMainBinding
import java.nio.ByteBuffer
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale
import java.util.concurrent.ExecutorService
import java.util.concurrent.Executors
import java.util.concurrent.atomic.AtomicBoolean

class MainActivity : AppCompatActivity() {

    private lateinit var binding: ActivityMainBinding
    private lateinit var cameraExecutor: ExecutorService
    private lateinit var nativeFramer: NativeAutoFramer
    private lateinit var faceDetector: FaceDetector

    private var lensFacing = CameraSelector.LENS_FACING_FRONT
    private var currentMode = FramingMode.PRESENTER
    private var currentTightness = CropTightness.MEDIUM
    private var currentSpeed = TrackingSpeed.MEDIUM
    private var autoFrameEnabled = true
    private var hudEnabled = true
    private var isObjectLocked = false
    private var isPersonLocked = false
    private var isManualFocus = false
    private var manualFocusDistance = 2.0f
    private var boundCamera: Camera? = null

    private var fpsFrameCount = 0
    private var fpsLastTimestampNs = System.nanoTime()
    private var currentFps = 0f

    // Latest detected faces (upright normalized coords) for tap-to-select person vs object.
    @Volatile private var latestFaces: List<SubjectDetection> = emptyList()
    private val mlkitBusy = AtomicBoolean(false)
    @Volatile private var consecutiveNoFaceFrames = 0

    // Current PreviewView transform so overlay stays glued to zoomed subjects.
    @Volatile private var currentScale = 1f
    @Volatile private var currentTx = 0f
    @Volatile private var currentTy = 0f

    // Video recording state
    private val recordLock = Any()
    @Volatile private var isRecording = false
    private var mediaRecorder: MediaRecorder? = null
    private var recordSurface: Surface? = null
    private var recordPfd: ParcelFileDescriptor? = null
    private var recordUri: Uri? = null
    private var lastSavedUri: Uri? = null
    private var recordStartMs = 0L

    // Recording orientation: true = Vertical 9:16 (720x1280), false = Horizontal 16:9 (1280x720)
    private var isVerticalVideo = true
    private var recWidth = 720
    private var recHeight = 1280
    private var recordRgbaBuffer: ByteBuffer = ByteBuffer.allocateDirect(recWidth * recHeight * 4)
    private var recordBitmap: Bitmap = Bitmap.createBitmap(recWidth, recHeight, Bitmap.Config.ARGB_8888)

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
        nativeFramer = NativeAutoFramer(currentMode, smoothing = 0.72f, maxZoom = 2.8f)
        nativeFramer.setFramingOptions(currentMode, currentTightness, currentSpeed, maxZoom = 2.8f)

        val detectorOptions = FaceDetectorOptions.Builder()
            .setPerformanceMode(FaceDetectorOptions.PERFORMANCE_MODE_FAST)
            .setMinFaceSize(0.05f)
            .enableTracking()
            .build()
        faceDetector = FaceDetection.getClient(detectorOptions)

        // TextureView ensures smooth virtual PTZ scale/translation transforms on Samsung One UI.
        binding.previewView.implementationMode = PreviewView.ImplementationMode.COMPATIBLE

        setupControls()
        updateOptionHighlights()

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
            if (isRecording) stopRecording() else startRecording()
        }

        binding.btnGallery.setOnClickListener { openGallery() }

        binding.btnAspectRatio.setOnClickListener {
            if (isRecording) {
                Toast.makeText(this, "Stop recording before changing orientation", Toast.LENGTH_SHORT).show()
                return@setOnClickListener
            }
            toggleVideoAspectRatio()
        }

        binding.btnToggleAutoFrame.setOnClickListener {
            autoFrameEnabled = !autoFrameEnabled
            binding.btnToggleAutoFrame.text = if (autoFrameEnabled) "AUTO" else "OFF"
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
            clearTargetLock(showToast = false)
            latestFaces = emptyList()
            consecutiveNoFaceFrames = 0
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
            if (isManualFocus) applyFocusSettings()
        })

        // Framing modes
        binding.tabSolo.setOnClickListener { applyOptions(mode = FramingMode.SOLO) }
        binding.tabPresenter.setOnClickListener { applyOptions(mode = FramingMode.PRESENTER) }
        binding.tabGroup.setOnClickListener { applyOptions(mode = FramingMode.GROUP) }

        // Crop tightness (Close / Medium / Wide)
        binding.btnTightClose.setOnClickListener { applyOptions(tightness = CropTightness.CLOSE) }
        binding.btnTightMid.setOnClickListener { applyOptions(tightness = CropTightness.MEDIUM) }
        binding.btnTightWide.setOnClickListener { applyOptions(tightness = CropTightness.WIDE) }

        // Tracking speed (Slow / Medium / Fast)
        binding.btnSpeedSlow.setOnClickListener { applyOptions(speed = TrackingSpeed.SLOW) }
        binding.btnSpeedMed.setOnClickListener { applyOptions(speed = TrackingSpeed.MEDIUM) }
        binding.btnSpeedFast.setOnClickListener { applyOptions(speed = TrackingSpeed.FAST) }

        binding.btnUnlockTarget.setOnClickListener { clearTargetLock(showToast = true) }

        binding.overlayView.setOnTouchListener { _, event ->
            if (event.action == MotionEvent.ACTION_UP) {
                handleTapToTrackAndFocus(event.x, event.y)
            }
            true
        }
    }

    private fun toggleVideoAspectRatio() {
        isVerticalVideo = !isVerticalVideo
        if (isVerticalVideo) {
            recWidth = 720
            recHeight = 1280
            binding.btnAspectRatio.text = "9:16"
        } else {
            recWidth = 1280
            recHeight = 720
            binding.btnAspectRatio.text = "16:9"
        }

        synchronized(recordLock) {
            recordRgbaBuffer = ByteBuffer.allocateDirect(recWidth * recHeight * 4)
            recordBitmap = Bitmap.createBitmap(recWidth, recHeight, Bitmap.Config.ARGB_8888)
        }

        // Update viewfinder aspect ratio so what you see matches the recorded MP4 1:1.
        val lp = binding.previewContainer.layoutParams as ConstraintLayout.LayoutParams
        lp.dimensionRatio = if (isVerticalVideo) "W,9:16" else "H,16:9"
        binding.previewContainer.layoutParams = lp
        resetPreviewTransform()

        val label = if (isVerticalVideo) "Vertical 9:16 (720x1280)" else "Horizontal 16:9 (1280x720)"
        Toast.makeText(this, label, Toast.LENGTH_SHORT).show()
    }

    private fun applyOptions(
        mode: FramingMode = currentMode,
        tightness: CropTightness = currentTightness,
        speed: TrackingSpeed = currentSpeed
    ) {
        currentMode = mode
        currentTightness = tightness
        currentSpeed = speed
        nativeFramer.setFramingOptions(currentMode, currentTightness, currentSpeed, maxZoom = 2.8f)
        updateOptionHighlights()
    }

    private fun updateOptionHighlights() {
        val yellow = Color.parseColor("#FFD600")
        val gray = Color.parseColor("#9CA3AF")
        val bgActive = Color.parseColor("#33FFD600")
        val bgInactive = Color.parseColor("#26FFFFFF")

        binding.tabSolo.setTextColor(if (currentMode == FramingMode.SOLO) yellow else gray)
        binding.tabPresenter.setTextColor(if (currentMode == FramingMode.PRESENTER) yellow else gray)
        binding.tabGroup.setTextColor(if (currentMode == FramingMode.GROUP) yellow else gray)

        binding.btnTightClose.setTextColor(if (currentTightness == CropTightness.CLOSE) yellow else gray)
        binding.btnTightClose.setBackgroundColor(if (currentTightness == CropTightness.CLOSE) bgActive else bgInactive)
        binding.btnTightMid.setTextColor(if (currentTightness == CropTightness.MEDIUM) yellow else gray)
        binding.btnTightMid.setBackgroundColor(if (currentTightness == CropTightness.MEDIUM) bgActive else bgInactive)
        binding.btnTightWide.setTextColor(if (currentTightness == CropTightness.WIDE) yellow else gray)
        binding.btnTightWide.setBackgroundColor(if (currentTightness == CropTightness.WIDE) bgActive else bgInactive)

        binding.btnSpeedSlow.setTextColor(if (currentSpeed == TrackingSpeed.SLOW) yellow else gray)
        binding.btnSpeedSlow.setBackgroundColor(if (currentSpeed == TrackingSpeed.SLOW) bgActive else bgInactive)
        binding.btnSpeedMed.setTextColor(if (currentSpeed == TrackingSpeed.MEDIUM) yellow else gray)
        binding.btnSpeedMed.setBackgroundColor(if (currentSpeed == TrackingSpeed.MEDIUM) bgActive else bgInactive)
        binding.btnSpeedFast.setTextColor(if (currentSpeed == TrackingSpeed.FAST) yellow else gray)
        binding.btnSpeedFast.setBackgroundColor(if (currentSpeed == TrackingSpeed.FAST) bgActive else bgInactive)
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

    private fun clearTargetLock(showToast: Boolean) {
        isObjectLocked = false
        isPersonLocked = false
        nativeFramer.clearTarget()
        binding.btnUnlockTarget.visibility = View.GONE
        if (showToast) {
            Toast.makeText(this, "Auto-framing all people", Toast.LENGTH_SHORT).show()
        }
    }

    private fun handleTapToTrackAndFocus(touchX: Float, touchY: Float) {
        val viewW = binding.previewView.width.toFloat()
        val viewH = binding.previewView.height.toFloat()
        if (viewW <= 0f || viewH <= 0f) return

        binding.overlayView.showTapReticle(touchX, touchY)

        // Invert the current PreviewView ePTZ zoom & pan transform to get true sensor coords.
        val unscaledX = (touchX - viewW * 0.5f - currentTx) / currentScale.coerceAtLeast(1f) + viewW * 0.5f
        val unscaledY = (touchY - viewH * 0.5f - currentTy) / currentScale.coerceAtLeast(1f) + viewH * 0.5f

        val viewNormX = (unscaledX / viewW).coerceIn(0f, 1f)
        val viewNormY = (unscaledY / viewH).coerceIn(0f, 1f)
        val isFront = lensFacing == CameraSelector.LENS_FACING_FRONT
        val normX = if (isFront) 1f - viewNormX else viewNormX
        val normY = viewNormY

        // If user tapped on/near a detected person, sticky-lock onto that person via ML Kit.
        val tappedFace = latestFaces.firstOrNull { face ->
            val pad = 0.08f
            normX >= face.bbox.left - pad && normX <= face.bbox.right + pad &&
                normY >= face.bbox.top - pad && normY <= face.bbox.bottom + pad
        }

        if (tappedFace != null) {
            isObjectLocked = false
            isPersonLocked = true
            nativeFramer.selectPerson(tappedFace.bbox.centerX(), tappedFace.bbox.centerY())
            binding.btnUnlockTarget.text = "PERSON LOCKED · TAP TO UNLOCK"
            binding.btnUnlockTarget.visibility = View.VISIBLE
            Toast.makeText(this, "Locked on person", Toast.LENGTH_SHORT).show()
        } else {
            // Otherwise lock Rust visual tracker onto the tapped object.
            isPersonLocked = false
            isObjectLocked = true
            nativeFramer.lockTarget(normX, normY)
            binding.btnUnlockTarget.text = "OBJECT LOCKED · TAP TO UNLOCK"
            binding.btnUnlockTarget.visibility = View.VISIBLE
            Toast.makeText(this, "Locked on object", Toast.LENGTH_SHORT).show()
        }

        // Also trigger hardware optical focus on the Samsung S21 FE lens.
        if (!isManualFocus) {
            val factory = binding.previewView.meteringPointFactory
            val point = factory.createPoint(touchX, touchY)
            val action = FocusMeteringAction.Builder(point)
                .setAutoCancelDuration(3, java.util.concurrent.TimeUnit.SECONDS)
                .build()
            boundCamera?.cameraControl?.startFocusAndMetering(action)
        }
    }

    @OptIn(ExperimentalCamera2Interop::class)
    private fun applyFocusSettings() {
        val cam = boundCamera ?: return
        val cam2 = Camera2CameraControl.from(cam.cameraControl)
        if (isManualFocus) {
            val options = CaptureRequestOptions.Builder()
                .setCaptureRequestOption(
                    CaptureRequest.CONTROL_AF_MODE,
                    CameraMetadata.CONTROL_AF_MODE_OFF
                )
                .setCaptureRequestOption(
                    CaptureRequest.LENS_FOCUS_DISTANCE,
                    manualFocusDistance
                )
                .build()
            cam2.setCaptureRequestOptions(options)
        } else {
            // Clear overrides so Samsung's back-camera Dual-Pixel AF runs natively.
            cam2.clearCaptureRequestOptions()
        }
    }

    private fun startCamera() {
        val cameraProviderFuture = ProcessCameraProvider.getInstance(this)
        cameraProviderFuture.addListener({
            val cameraProvider = cameraProviderFuture.get()

            val resolutionSelector = ResolutionSelector.Builder()
                .setAspectRatioStrategy(AspectRatioStrategy.RATIO_16_9_FALLBACK_AUTO_STRATEGY)
                .setResolutionStrategy(
                    ResolutionStrategy(
                        Size(1920, 1080),
                        ResolutionStrategy.FALLBACK_RULE_CLOSEST_HIGHER_THEN_LOWER
                    )
                )
                .build()

            val preview = Preview.Builder()
                .setResolutionSelector(resolutionSelector)
                .build()
                .also { it.setSurfaceProvider(binding.previewView.surfaceProvider) }

            // Request 1080p Full HD analysis frames so 1.5x–2.8x digital zooms stay razor sharp!
            val imageAnalysis = ImageAnalysis.Builder()
                .setResolutionSelector(resolutionSelector)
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

    @OptIn(ExperimentalGetImage::class)
    private fun analyzeFrame(image: ImageProxy) {
        val isFront = lensFacing == CameraSelector.LENS_FACING_FRONT
        val rotDeg = image.imageInfo.rotationDegrees

        if (image.planes.size < 3) {
            image.close()
            return
        }

        val yPlane = image.planes[0]
        val uPlane = image.planes[1]
        val vPlane = image.planes[2]

        // If user explicitly locked onto a non-face object, use Rust TargetTracker directly.
        if (isObjectLocked) {
            try {
                val result = nativeFramer.processYuv420(
                    width = image.width,
                    height = image.height,
                    yBuffer = yPlane.buffer,
                    yRowStride = yPlane.rowStride,
                    uBuffer = uPlane.buffer,
                    vBuffer = vPlane.buffer,
                    uvRowStride = uPlane.rowStride,
                    uvPixelStride = uPlane.pixelStride,
                    rotationDeg = rotDeg
                )
                updateFps()
                handleFramingResult(result, image, isFront, rotDeg, isLocked = true)
            } finally {
                image.close()
            }
            return
        }

        // Keep Rust's YCbCr grid warm so tapping an object locks instantaneously.
        nativeFramer.refreshGridsYuv420(
            width = image.width,
            height = image.height,
            yBuffer = yPlane.buffer,
            yRowStride = yPlane.rowStride,
            uBuffer = uPlane.buffer,
            vBuffer = vPlane.buffer,
            uvRowStride = uPlane.rowStride,
            uvPixelStride = uPlane.pixelStride,
            rotationDeg = rotDeg
        )

        val mediaImage = image.image
        if (mediaImage == null || !mlkitBusy.compareAndSet(false, true)) {
            // Still feed latest known faces to keep ePTZ animation silky smooth at full FPS!
            try {
                val result = nativeFramer.updateDetections(latestFaces)
                updateFps()
                handleFramingResult(result, image, isFront, rotDeg, isLocked = isPersonLocked)
            } finally {
                image.close()
            }
            return
        }

        val uprightW = if (rotDeg == 90 || rotDeg == 270) image.height.toFloat() else image.width.toFloat()
        val uprightH = if (rotDeg == 90 || rotDeg == 270) image.width.toFloat() else image.height.toFloat()
        val inputImage = InputImage.fromMediaImage(mediaImage, rotDeg)

        faceDetector.process(inputImage)
            .addOnSuccessListener { faces ->
                val detected = faces.map { face ->
                    val b = face.boundingBox
                    SubjectDetection(
                        bbox = RectF(
                            (b.left / uprightW).coerceIn(0f, 1f),
                            (b.top / uprightH).coerceIn(0f, 1f),
                            (b.right / uprightW).coerceIn(0f, 1f),
                            (b.bottom / uprightH).coerceIn(0f, 1f)
                        ),
                        confidence = 0.98f
                    )
                }
                latestFaces = detected
                val result = if (detected.isNotEmpty()) {
                    consecutiveNoFaceFrames = 0
                    nativeFramer.updateDetections(detected)
                } else {
                    consecutiveNoFaceFrames++
                    // If no face is visible (e.g. back camera subject turned away or object),
                    // fall back to Rust motion/subject tracking after a brief grace period.
                    if (!isPersonLocked && consecutiveNoFaceFrames > 8 && image.planes.size >= 3) {
                        nativeFramer.processYuv420(
                            width = image.width,
                            height = image.height,
                            yBuffer = image.planes[0].buffer,
                            yRowStride = image.planes[0].rowStride,
                            uBuffer = image.planes[1].buffer,
                            vBuffer = image.planes[2].buffer,
                            uvRowStride = image.planes[1].rowStride,
                            uvPixelStride = image.planes[1].pixelStride,
                            rotationDeg = rotDeg
                        )
                    } else {
                        nativeFramer.updateDetections(emptyList())
                    }
                }
                updateFps()
                handleFramingResult(result, image, isFront, rotDeg, isLocked = isPersonLocked)
            }
            .addOnFailureListener {
                val result = nativeFramer.updateDetections(emptyList())
                updateFps()
                handleFramingResult(result, image, isFront, rotDeg, isLocked = false)
            }
            .addOnCompleteListener {
                mlkitBusy.set(false)
                image.close()
            }
    }

    private fun handleFramingResult(
        result: FramingResult?,
        image: ImageProxy,
        isFront: Boolean,
        rotDeg: Int,
        isLocked: Boolean
    ) {
        if (result == null) return

        if (isRecording && image.planes.size >= 3) {
            try {
                val cropToRecord = if (autoFrameEnabled) result.crop else RectF(0f, 0f, 1f, 1f)
                writeFrameToRecorder(
                    width = image.width,
                    height = image.height,
                    yBuf = image.planes[0].buffer,
                    yRowStride = image.planes[0].rowStride,
                    uBuf = image.planes[1].buffer,
                    vBuf = image.planes[2].buffer,
                    uvRowStride = image.planes[1].rowStride,
                    uvPixelStride = image.planes[1].pixelStride,
                    rotationDeg = rotDeg,
                    mirrorX = isFront,
                    crop = cropToRecord
                )
            } catch (_: Exception) {}
        }

        runOnUiThread {
            if (autoFrameEnabled) {
                applyVirtualPtzTransform(result, isFront)
            } else {
                resetPreviewTransform()
            }

            binding.overlayView.updateResult(
                result = result,
                isFrontCamera = isFront,
                hudEnabled = hudEnabled,
                isTargetLocked = isLocked,
                scale = currentScale,
                tx = currentTx,
                ty = currentTy
            )

            val label = when {
                isObjectLocked -> "OBJECT"
                isPersonLocked -> "LOCKED"
                result.detections.size >= 2 && currentMode == FramingMode.GROUP -> "${result.detections.size} FACES"
                result.trackingLocked -> "TRACKING"
                else -> "SCANNING"
            }
            binding.tvTelemetry.text = String.format(
                Locale.US,
                "%s · %.1fx · %.0f FPS",
                label,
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
                if (hasAudio) setAudioSource(MediaRecorder.AudioSource.MIC)
                setVideoSource(MediaRecorder.VideoSource.SURFACE)
                setOutputFormat(MediaRecorder.OutputFormat.MPEG_4)
                setVideoEncoder(MediaRecorder.VideoEncoder.H264)
                setVideoSize(recWidth, recHeight)
                setVideoFrameRate(30)
                setVideoEncodingBitRate(10_000_000)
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
            try { mediaRecorder?.stop() } catch (_: Exception) {}
            try { mediaRecorder?.release() } catch (_: Exception) {}
            try { recordPfd?.close() } catch (_: Exception) {}
            mediaRecorder = null
            recordSurface = null
            recordPfd = null
            recordUri = null
        }

        if (uriToFinalize != null) {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                val done = ContentValues().apply { put(MediaStore.Video.Media.IS_PENDING, 0) }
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
            width, height, yBuf, yRowStride, uBuf, vBuf, uvRowStride, uvPixelStride,
            rotationDeg, mirrorX, crop, recordRgbaBuffer, recWidth, recHeight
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
            } catch (_: Exception) {}
        }
    }

    private fun applyVirtualPtzTransform(result: FramingResult, isFront: Boolean) {
        val viewW = binding.previewView.width.toFloat()
        val viewH = binding.previewView.height.toFloat()
        if (viewW <= 0f || viewH <= 0f) return

        val cropCenterX = if (isFront) 1f - result.crop.centerX() else result.crop.centerX()
        val cropCenterY = result.crop.centerY()

        val scale = result.zoom.coerceIn(1.0f, 2.8f)
        val maxTranslateX = viewW * (scale - 1f) * 0.5f
        val maxTranslateY = viewH * (scale - 1f) * 0.5f

        val tx = ((0.5f - cropCenterX) * viewW * scale).coerceIn(-maxTranslateX, maxTranslateX)
        val ty = ((0.5f - cropCenterY) * viewH * scale).coerceIn(-maxTranslateY, maxTranslateY)

        currentScale = scale
        currentTx = tx
        currentTy = ty

        binding.previewView.scaleX = scale
        binding.previewView.scaleY = scale
        binding.previewView.translationX = tx
        binding.previewView.translationY = ty
    }

    private fun resetPreviewTransform() {
        currentScale = 1f
        currentTx = 0f
        currentTy = 0f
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
        if (isRecording) stopRecording()
        faceDetector.close()
        cameraExecutor.shutdown()
        nativeFramer.close()
    }
}
