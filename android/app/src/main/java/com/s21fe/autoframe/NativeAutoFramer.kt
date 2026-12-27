package com.s21fe.autoframe

import android.graphics.RectF
import java.nio.ByteBuffer

enum class FramingMode(val id: Int) {
    SOLO(0),
    GROUP(1),
    PRESENTER(2)
}

data class SubjectDetection(
    val bbox: RectF,
    val confidence: Float
)

data class FramingResult(
    val crop: RectF,
    val zoom: Float,
    val trackingLocked: Boolean,
    val procTimeMs: Float,
    val detections: List<SubjectDetection>
)

/**
 * JNI bridge to the pure-Rust `autoframe_core` library (`libautoframe_core.so`).
 */
class NativeAutoFramer(
    mode: FramingMode = FramingMode.SOLO,
    smoothing: Float = 0.78f,
    maxZoom: Float = 2.5f
) : AutoCloseable {

    private var nativeHandle: Long = nativeCreate(mode.id, smoothing, maxZoom)
    private val outBuffer = FloatArray(33) // 8 header + up to 5 detections * 5 floats

    fun setConfig(mode: FramingMode, smoothing: Float, maxZoom: Float) {
        if (nativeHandle != 0L) {
            nativeSetConfig(nativeHandle, mode.id, smoothing, maxZoom)
        }
    }

    fun reset() {
        if (nativeHandle != 0L) {
            nativeReset(nativeHandle)
        }
    }

    fun processYuv420(
        width: Int,
        height: Int,
        yBuffer: ByteBuffer,
        yRowStride: Int,
        uBuffer: ByteBuffer,
        vBuffer: ByteBuffer,
        uvRowStride: Int,
        uvPixelStride: Int,
        rotationDeg: Int
    ): FramingResult? {
        if (nativeHandle == 0L) return null

        val rc = nativeProcessYuv420(
            nativeHandle,
            width,
            height,
            yBuffer,
            yRowStride,
            uBuffer,
            vBuffer,
            uvRowStride,
            uvPixelStride,
            rotationDeg,
            outBuffer
        )
        if (rc != 0) return null

        val cropX = outBuffer[0]
        val cropY = outBuffer[1]
        val cropW = outBuffer[2]
        val cropH = outBuffer[3]
        val zoom = outBuffer[4]
        val locked = outBuffer[5] >= 0.5f
        val procMs = outBuffer[6]
        val detCount = outBuffer[7].toInt().coerceIn(0, 5)

        val detections = ArrayList<SubjectDetection>(detCount)
        for (i in 0 until detCount) {
            val base = 8 + i * 5
            val x = outBuffer[base]
            val y = outBuffer[base + 1]
            val w = outBuffer[base + 2]
            val h = outBuffer[base + 3]
            val conf = outBuffer[base + 4]
            detections.add(SubjectDetection(RectF(x, y, x + w, y + h), conf))
        }

        return FramingResult(
            crop = RectF(cropX, cropY, cropX + cropW, cropY + cropH),
            zoom = zoom,
            trackingLocked = locked,
            procTimeMs = procMs,
            detections = detections
        )
    }

    override fun close() {
        if (nativeHandle != 0L) {
            nativeDestroy(nativeHandle)
            nativeHandle = 0L
        }
    }

    companion object {
        init {
            System.loadLibrary("autoframe_core")
        }

        @JvmStatic
        private external fun nativeCreate(mode: Int, smoothing: Float, maxZoom: Float): Long

        @JvmStatic
        private external fun nativeDestroy(handle: Long)

        @JvmStatic
        private external fun nativeSetConfig(
            handle: Long,
            mode: Int,
            smoothing: Float,
            maxZoom: Float
        )

        @JvmStatic
        private external fun nativeReset(handle: Long)

        @JvmStatic
        private external fun nativeProcessYuv420(
            handle: Long,
            width: Int,
            height: Int,
            yBuf: ByteBuffer,
            yRowStride: Int,
            uBuf: ByteBuffer,
            vBuf: ByteBuffer,
            uvRowStride: Int,
            uvPixelStride: Int,
            rotationDeg: Int,
            outArray: FloatArray
        ): Int
    }
}
