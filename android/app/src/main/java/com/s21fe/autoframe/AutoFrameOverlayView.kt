package com.s21fe.autoframe

import android.content.Context
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Paint
import android.graphics.RectF
import android.util.AttributeSet
import android.view.View

/**
 * Draws real-time AI subject bounding boxes and virtual PTZ crop HUD over the camera preview.
 */
class AutoFrameOverlayView @JvmOverloads constructor(
    context: Context,
    attrs: AttributeSet? = null
) : View(context, attrs) {

    private var latestResult: FramingResult? = null
    private var showHud: Boolean = true
    private var mirrorX: Boolean = false
    private var targetLockedMode: Boolean = false

    private val boxPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        style = Paint.Style.STROKE
        strokeWidth = 5f
        color = Color.parseColor("#00E676")
    }

    private val cropPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        style = Paint.Style.STROKE
        strokeWidth = 3f
        color = Color.parseColor("#40C4FF")
    }

    private val labelBgPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        style = Paint.Style.FILL
        color = Color.argb(180, 0, 0, 0)
    }

    private val labelTextPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        color = Color.WHITE
        textSize = 32f
    }

    fun updateResult(
        result: FramingResult?,
        isFrontCamera: Boolean,
        hudEnabled: Boolean,
        isTargetLocked: Boolean = false
    ) {
        latestResult = result
        mirrorX = isFrontCamera
        showHud = hudEnabled
        targetLockedMode = isTargetLocked
        postInvalidateOnAnimation()
    }

    override fun onDraw(canvas: Canvas) {
        super.onDraw(canvas)
        if (!showHud) return
        val res = latestResult ?: return
        val w = width.toFloat()
        val h = height.toFloat()
        if (w <= 0f || h <= 0f) return

        // Draw virtual PTZ crop indicator in normalized view space.
        val cropRect = mapNormalizedRect(res.crop, w, h)
        canvas.drawRoundRect(cropRect, 18f, 18f, cropPaint)

        // Draw detected subjects.
        for ((index, det) in res.detections.withIndex()) {
            val r = mapNormalizedRect(det.bbox, w, h)
            boxPaint.color = if (index == 0) {
                Color.parseColor("#00E676")
            } else {
                Color.parseColor("#FFD54F")
            }
            canvas.drawRoundRect(r, 14f, 14f, boxPaint)

            val label = if (targetLockedMode && index == 0) {
                "LOCKED ${(det.confidence * 100).toInt()}%"
            } else {
                "Track ${(det.confidence * 100).toInt()}%"
            }
            val textW = labelTextPaint.measureText(label)
            val bgRect = RectF(r.left, (r.top - 42f).coerceAtLeast(0f), r.left + textW + 20f, r.top.coerceAtLeast(42f))
            canvas.drawRoundRect(bgRect, 8f, 8f, labelBgPaint)
            canvas.drawText(label, bgRect.left + 10f, bgRect.bottom - 10f, labelTextPaint)
        }
    }

    private fun mapNormalizedRect(norm: RectF, viewW: Float, viewH: Float): RectF {
        val left = if (mirrorX) (1f - norm.right) * viewW else norm.left * viewW
        val right = if (mirrorX) (1f - norm.left) * viewW else norm.right * viewW
        return RectF(
            left.coerceIn(0f, viewW),
            (norm.top * viewH).coerceIn(0f, viewH),
            right.coerceIn(0f, viewW),
            (norm.bottom * viewH).coerceIn(0f, viewH)
        )
    }
}
