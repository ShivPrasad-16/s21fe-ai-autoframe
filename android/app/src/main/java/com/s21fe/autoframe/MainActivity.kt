package com.s21fe.autoframe

import android.Manifest
import android.content.pm.PackageManager
import android.os.Bundle
import android.util.Size
import android.widget.Toast
import androidx.activity.result.contract.ActivityResultContracts
import androidx.appcompat.app.AppCompatActivity
import androidx.camera.core.CameraSelector
import androidx.camera.core.ImageAnalysis
import androidx.camera.core.ImageProxy
import androidx.camera.core.Preview
import androidx.camera.lifecycle.ProcessCameraProvider
import androidx.camera.view.PreviewView
import androidx.core.content.ContextCompat
import com.google.android.material.slider.Slider
import com.s21fe.autoframe.databinding.ActivityMainBinding
import java.util.concurrent.ExecutorService
import java.util.concurrent.Executors

class MainActivity : AppCompatActivity() {

    private lateinit var binding: ActivityMainBinding
    private lateinit var cameraExecutor: ExecutorService
    private lateinit var nativeFramer: NativeAutoFramer

    private var lensFacing = CameraSelector.LENS_FACING_FRONT
    private var currentMode = FramingMode.SOLO
    private var smoothing = 0.78f
    private var autoFrameEnabled = true
    private var hudEnabled = true

    private var fpsFrameCount = 0
    private var fpsLastTimestampNs = System.nanoTime()
    private var currentFps = 0f

    private val permissionLauncher = registerForActivityResult(
        ActivityResultContracts.RequestPermission()
    ) { granted ->
        if (granted) {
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
        // Use TextureView (COMPATIBLE) so virtual PTZ scale/translation transforms work cleanly on One UI.
        binding.previewView.implementationMode = PreviewView.ImplementationMode.COMPATIBLE

        setupControls()

        if (ContextCompat.checkSelfPermission(this, Manifest.permission.CAMERA)
            == PackageManager.PERMISSION_GRANTED
        ) {
            startCamera()
        } else {
            permissionLauncher.launch(Manifest.permission.CAMERA)
        }
    }

    private fun setupControls() {
        binding.btnToggleAutoFrame.setOnClickListener {
            autoFrameEnabled = !autoFrameEnabled
            binding.btnToggleAutoFrame.text = if (autoFrameEnabled) "Auto-Frame: ON" else "Auto-Frame: OFF"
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
            nativeFramer.reset()
            startCamera()
        }

        binding.btnToggleHud.setOnClickListener {
            hudEnabled = !hudEnabled
            binding.btnToggleHud.text = if (hudEnabled) "HUD: ON" else "HUD: OFF"
        }

        binding.chipGroupMode.setOnCheckedStateChangeListener { _, checkedIds ->
            currentMode = when (checkedIds.firstOrNull()) {
                R.id.chipGroup -> FramingMode.GROUP
                R.id.chipPresenter -> FramingMode.PRESENTER
                else -> FramingMode.SOLO
            }
            nativeFramer.setConfig(currentMode, smoothing, 2.5f)
        }

        binding.sliderSmoothing.addOnChangeListener(Slider.OnChangeListener { _, value, _ ->
            smoothing = value
            nativeFramer.setConfig(currentMode, smoothing, 2.5f)
        })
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
            cameraProvider.bindToLifecycle(this, selector, preview, imageAnalysis)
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
                binding.overlayView.updateResult(result, isFront, hudEnabled)
                runOnUiThread {
                    if (autoFrameEnabled) {
                        applyVirtualPtzTransform(result, isFront)
                    }
                    val status = if (result.trackingLocked) "LOCKED" else "SEARCHING"
                    binding.tvTelemetry.text = String.format(
                        "%s  |  %.1f FPS  |  Rust %.2f ms  |  %.2fx",
                        status,
                        currentFps,
                        result.procTimeMs,
                        result.zoom
                    )
                }
            }
        } finally {
            image.close()
        }
    }

    /**
     * Applies smooth virtual Pan-Tilt-Zoom to the PreviewView based on Rust's crop rectangle.
     */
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
        cameraExecutor.shutdown()
        nativeFramer.close()
    }
}
