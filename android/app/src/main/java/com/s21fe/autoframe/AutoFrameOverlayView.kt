package com.s21fe.autoframe

import android.content.Context
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Paint
import android.graphics.RectF
import android.util.AttributeSet
import android.view.View

/**
 * Draws Sony/Samsung-style tracking corner brackets glued directly onto the zoomed & panned
 * subject inside PreviewView, plus a transient tap-to-lock focus reticle.
 */
class AutoFrameOverlayView @JvmOverloads constructor(
    context: Context,
    attrs: AttributeSet? = null
) : View(context, attrs) {

    private var latestResult: FramingResult? = null
    private var showHud: Boolean = true
    private var mirrorX: Boolean = false
    private var targetLockedMode: Boolean = false

    // Exact same transform currently applied to PreviewView so boxes stay aligned when zoomed/panned.
    private var viewScale: Float = 1f
    private var viewTx: Float = 0f
    private var viewTy: Float = 0f

    // Transient tap indicator ring.
    private var tapX: Float = -1f
    private var tapY: Float = -1f
    private var tapTimestampMs: Long = 0L

    private val bracketPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        style = Paint.Style.STROKE
        strokeWidth = 6f
        strokeCap = Paint.Cap.ROUND
        color = Color.parseColor("#FFD600")
    }

    private val secondaryBracketPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        style = Paint.Style.STROKE
        strokeWidth = 4f
        strokeCap = Paint.Cap.ROUND
        color = Color.parseColor("#CCFFFFFF")
    }

    private val tapRingPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        style = Paint.Style.STROKE
        strokeWidth = 5f
        color = Color.parseColor("#FFD600")
    }

    private val labelBgPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        style = Paint.Style.FILL
        color = Color.argb(180, 0, 0, 0)
    }

    private val labelTextPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        color = Color.parseColor("#FFD600")
        textSize = 28f
        isFakeBoldText = true
    }

    fun updateResult(
        result: FramingResult?,
        isFrontCamera: Boolean,
        hudEnabled: Boolean,
        isTargetLocked: Boolean,
        scale: Float,
        tx: Float,
        ty: Float
    ) {
        latestResult = result
        mirrorX = isFrontCamera
        showHud = hudEnabled
        targetLockedMode = isTargetLocked
        viewScale = scale
        viewTx = tx
        viewTy = ty
        postInvalidateOnAnimation()
    }

    fun showTapReticle(x: Float, y: Float) {
        tapX = x
        tapY = y
        tapTimestampMs = System.currentTimeMillis()
        postInvalidateOnAnimation()
    }

    override fun onDraw(canvas: Canvas) {
        super.onDraw(canvas)
        val w = width.toFloat()
        val h = height.toFloat()
        if (w <= 0f || h <= 0f) return

        // Draw transient tap-focus reticle for 900ms.
        val tapAge = System.currentTimeMillis() - tapTimestampMs
        if (tapX >= 0f && tapAge in 0..900) {
            val alpha = ((1f - tapAge / 900f) * 255).toInt().coerceIn(0, 255)
            tapRingPaint.alpha = alpha
            val radius = 46f - (tapAge / 900f) * 10f
            canvas.drawCircle(tapX, tapY, radius, tapRingPaint)
            postInvalidateOnAnimation()
        }

        if (!showHud) return
        val res = latestResult ?: return

        // Draw corner brackets around each detected face/person/object in zoomed screen space.
        for ((index, det) in res.detections.withIndex()) {
            val r = mapToTransformedScreen(det.bbox, w, h)
            val paint = if (index == 0) bracketPaint else secondaryBracketPaint
            if (index == 0) {
                paint.color = if (targetLockedMode) Color.parseColor("#00E676") else Color.parseColor("#FFD600")
            }
            drawCornerBrackets(canvas, r, paint)

            if (index == 0) {
                val label = if (targetLockedMode) {
                    "LOCKED"
                } else {
                    String.format("AUTO %.1fx", res.zoom)
                }
                val textW = labelTextPaint.measureText(label)
                labelTextPaint.color = paint.color
                val bgTop = (r.top - 40f).coerceAtLeast(8f)
                val bgRect = RectF(r.left, bgTop, r.left + textW + 18f, bgTop + 36f)
                canvas.drawRoundRect(bgRect, 8f, 8f, labelBgPaint)
                canvas.drawText(label, bgRect.left + 9f, bgRect.bottom - 9f, labelTextPaint)
            }
        }
    }

    private fun drawCornerBrackets(canvas: Canvas, r: RectF, paint: Paint) {
        val len = (r.width().coerceAtMost(r.height()) * 0.24f).coerceIn(18f, 44f)
        // Top-left
        canvas.drawLine(r.left, r.top, r.left + len, r.top, paint)
        canvas.drawLine(r.left, r.top, r.left, r.top + len, paint)
        // Top-right
        canvas.drawLine(r.right - len, r.top, r.right, r.top, paint)
        canvas.drawLine(r.right, r.top, r.right, r.top + len, paint)
        // Bottom-left
        canvas.drawLine(r.left, r.bottom - len, r.left, r.bottom, paint)
        canvas.drawLine(r.left, r.bottom, r.left + len, r.bottom, paint)
        // Bottom-right
        canvas.drawLine(r.right - len, r.bottom, r.right, r.bottom, paint)
        canvas.drawLine(r.right, r.bottom - len, r.right, r.bottom, paint)
    }

    private fun mapToTransformedScreen(norm: RectF, viewW: Float, viewH: Float): RectF {
        val rawLeft = if (mirrorX) (1f - norm.right) * viewW else norm.left * viewW
        val rawRight = if (mirrorX) (1f - norm.left) * viewW else norm.right * viewW
        val rawTop = norm.top * viewH
        val rawBottom = norm.bottom * viewH

        val cx = viewW * 0.5f
        val cy = viewH * 0.5f

        val left = (rawLeft - cx) * viewScale + cx + viewTx
        val right = (rawRight - cx) * viewScale + cx + viewTx
        val top = (rawTop - cy) * viewScale + cy + viewTy
        val bottom = (rawBottom - cy) * viewScale + cy + viewTy

        return RectF(
            left.coerceIn(0f, viewW),
            top.coerceIn(0f, viewH),
            right.coerceIn(0f, viewW),
            bottom.coerceIn(0f, viewH)
        )
    }
}
