package com.s21fe.autoframe

import android.graphics.RectF
import java.nio.ByteBuffer

enum class FramingMode(val id: Int) {
    SOLO(0),
    GROUP(1),
    PRESENTER(2)
}

enum class CropTightness(val id: Int) {
    CLOSE(0),
    MEDIUM(1),
    WIDE(2)
}

enum class TrackingSpeed(val id: Int) {
    SLOW(0),
    MEDIUM(1),
    FAST(2)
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
 * JNI bridge to the pure-Rust `autoframe_core` ePTZ engine (`libautoframe_core.so`).
 */
class NativeAutoFramer(
    mode: FramingMode = FramingMode.PRESENTER,
    smoothing: Float = 0.72f,
    maxZoom: Float = 2.8f
) : AutoCloseable {

    private var nativeHandle: Long = nativeCreate(mode.id, smoothing, maxZoom)
    private val outBuffer = FloatArray(33) // 8 header + up to 5 detections * 5 floats
    private val detInputBuffer = FloatArray(25) // up to 5 detections * 5 floats

    fun setFramingOptions(
        mode: FramingMode,
        tightness: CropTightness,
        speed: TrackingSpeed,
        maxZoom: Float = 2.8f
    ) {
        if (nativeHandle != 0L) {
            nativeSetFramingOptions(nativeHandle, mode.id, tightness.id, speed.id, maxZoom)
        }
    }

    fun reset() {
        if (nativeHandle != 0L) {
            nativeReset(nativeHandle)
        }
    }

    fun selectPerson(normX: Float, normY: Float) {
        if (nativeHandle != 0L) {
            nativeSelectPerson(nativeHandle, normX, normY)
        }
    }

    fun lockTarget(normX: Float, normY: Float) {
        if (nativeHandle != 0L) {
            nativeLockTarget(nativeHandle, normX, normY)
        }
    }

    fun clearTarget() {
        if (nativeHandle != 0L) {
            nativeClearTarget(nativeHandle)
        }
    }

    fun refreshGridsYuv420(
        width: Int,
        height: Int,
        yBuffer: ByteBuffer,
        yRowStride: Int,
        uBuffer: ByteBuffer,
        vBuffer: ByteBuffer,
        uvRowStride: Int,
        uvPixelStride: Int,
        rotationDeg: Int
    ) {
        if (nativeHandle != 0L) {
            nativeRefreshGridsYuv420(
                nativeHandle,
                width,
                height,
                yBuffer,
                yRowStride,
                uBuffer,
                vBuffer,
                uvRowStride,
                uvPixelStride,
                rotationDeg
            )
        }
    }

    /**
     * Feeds ML Kit neural face detections (`[x, y, w, h, conf]`) into Rust's ePTZ engine.
     */
    fun updateDetections(detections: List<SubjectDetection>): FramingResult? {
        if (nativeHandle == 0L) return null
        val count = detections.size.coerceAtMost(5)
        for (i in 0 until count) {
            val d = detections[i]
            val b = i * 5
            detInputBuffer[b] = d.bbox.left
            detInputBuffer[b + 1] = d.bbox.top
            detInputBuffer[b + 2] = d.bbox.width()
            detInputBuffer[b + 3] = d.bbox.height()
            detInputBuffer[b + 4] = d.confidence
        }
        val rc = nativeUpdateDetections(nativeHandle, detInputBuffer, count, outBuffer)
        if (rc != 0) return null
        return unpackResult()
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
        return unpackResult()
    }

    private fun unpackResult(): FramingResult {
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

    fun renderCroppedRgba(
        width: Int,
        height: Int,
        yBuffer: ByteBuffer,
        yRowStride: Int,
        uBuffer: ByteBuffer,
        vBuffer: ByteBuffer,
        uvRowStride: Int,
        uvPixelStride: Int,
        rotationDeg: Int,
        mirrorX: Boolean,
        crop: RectF,
        outRgbaBuffer: ByteBuffer,
        outWidth: Int,
        outHeight: Int
    ): Boolean {
        val rc = nativeRenderCroppedRgba(
            width,
            height,
            yBuffer,
            yRowStride,
            uBuffer,
            vBuffer,
            uvRowStride,
            uvPixelStride,
            rotationDeg,
            if (mirrorX) 1 else 0,
            crop.left,
            crop.top,
            crop.width(),
            crop.height(),
            outRgbaBuffer,
            outWidth,
            outHeight
        )
        return rc == 0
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
        private external fun nativeSetFramingOptions(
            handle: Long,
            mode: Int,
            tightness: Int,
            speed: Int,
            maxZoom: Float
        )

        @JvmStatic
        private external fun nativeReset(handle: Long)

        @JvmStatic
        private external fun nativeSelectPerson(handle: Long, normX: Float, normY: Float)

        @JvmStatic
        private external fun nativeLockTarget(handle: Long, normX: Float, normY: Float)

        @JvmStatic
        private external fun nativeClearTarget(handle: Long)

        @JvmStatic
        private external fun nativeRefreshGridsYuv420(
            handle: Long,
            width: Int,
            height: Int,
            yBuf: ByteBuffer,
            yRowStride: Int,
            uBuf: ByteBuffer,
            vBuf: ByteBuffer,
            uvRowStride: Int,
            uvPixelStride: Int,
            rotationDeg: Int
        ): Int

        @JvmStatic
        private external fun nativeUpdateDetections(
            handle: Long,
            detsArray: FloatArray,
            detCount: Int,
            outArray: FloatArray
        ): Int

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

        @JvmStatic
        private external fun nativeRenderCroppedRgba(
            width: Int,
            height: Int,
            yBuf: ByteBuffer,
            yRowStride: Int,
            uBuf: ByteBuffer,
            vBuf: ByteBuffer,
            uvRowStride: Int,
            uvPixelStride: Int,
            rotationDeg: Int,
            mirrorX: Int,
            cropX: Float,
            cropY: Float,
            cropW: Float,
            cropH: Float,
            outRgbaBuf: ByteBuffer,
            outW: Int,
            outH: Int
        ): Int
    }
}
