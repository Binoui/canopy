package dev.binoui.canopy

import android.annotation.SuppressLint
import android.content.Context
import android.graphics.Canvas
import android.graphics.ColorFilter
import android.graphics.Paint
import android.graphics.PixelFormat
import android.graphics.Typeface
import android.graphics.drawable.Drawable
import android.os.Build
import android.text.Editable
import android.text.InputType
import android.text.Layout
import android.text.Spanned
import android.text.TextPaint
import android.text.TextWatcher
import android.text.style.CharacterStyle
import android.text.style.LeadingMarginSpan
import android.text.style.LineHeightSpan
import android.text.style.MetricAffectingSpan
import android.text.style.ReplacementSpan
import android.util.TypedValue
import android.view.Gravity
import android.view.MotionEvent
import android.view.ViewConfiguration
import android.view.inputmethod.EditorInfo
import android.view.inputmethod.InputMethodManager
import android.widget.EditText
import android.widget.ScrollView
import androidx.compose.ui.graphics.toArgb
import androidx.core.view.ViewCompat
import kotlin.math.abs
import kotlin.math.roundToInt

/** How a task starts, and how many characters that takes. */
private const val NEW_TASK = "- [ ] "
private const val MARK = NEW_TASK.length

internal fun CharSequence.lineStart(at: Int): Int = lastIndexOf('\n', at - 1) + 1

internal fun CharSequence.lineEnd(at: Int): Int = indexOf('\n', at).let { if (it < 0) length else it }

/** Whether the task on the line that starts at [start] is done, or null when that line is no task. */
internal fun CharSequence.task(start: Int): Boolean? {
    if (!startsWith("- [", start) || !startsWith("] ", start + 4)) return null
    return when (this[start + 3]) {
        ' ' -> false
        'x', 'X' -> true
        else -> null
    }
}

/** Where a new task goes and what to insert: on the empty line at [at], or else below the line written there. */
internal fun CharSequence.newTask(at: Int): Pair<Int, String> {
    val end = lineEnd(at)
    return if (end > 0 && lineStart(at) == end) end to NEW_TASK else end to "\n$NEW_TASK"
}

/**
 * A note's plain text, with its first line as a title and its tasks as boxes to tick. It is a
 * platform editor because that can draw a box in place of the characters that stand for it.
 */
@SuppressLint("AppCompatCustomView", "ViewConstructor")
internal class NoteEditor(context: Context, colors: Palette, private val changed: (String) -> Unit) : EditText(context) {
    private val density = resources.displayMetrics.density
    private val slop = ViewConfiguration.get(context).scaledTouchSlop
    private val look = Look(colors, density, sp(22f), sp(16.5f))
    private var quiet = false

    /** The start of the line whose box a finger is on. */
    private var pressed = -1
    private var pressedAt = 0f

    init {
        background = null
        gravity = Gravity.TOP or Gravity.START
        inputType = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_FLAG_MULTI_LINE or
            InputType.TYPE_TEXT_FLAG_CAP_SENTENCES or InputType.TYPE_TEXT_FLAG_AUTO_CORRECT
        imeOptions = EditorInfo.IME_FLAG_NO_EXTRACT_UI or EditorInfo.IME_FLAG_NO_FULLSCREEN
        hint = "Write a note…"
        setTextColor(colors.text.toArgb())
        setHintTextColor(colors.faint.toArgb())
        highlightColor = colors.green.copy(alpha = .32f).toArgb()
        setLineSpacing(look.spacing, 1f)
        size()
        if (Build.VERSION.SDK_INT >= 29) {
            val green = colors.green.toArgb()
            setTextCursorDrawable(Caret(green, (2 * density).roundToInt(), sp(24f).roundToInt(), (34 * density).roundToInt()))
            textSelectHandle?.mutate()?.let { it.setTint(green); setTextSelectHandle(it) }
            textSelectHandleLeft?.mutate()?.let { it.setTint(green); setTextSelectHandleLeft(it) }
            textSelectHandleRight?.mutate()?.let { it.setTint(green); setTextSelectHandleRight(it) }
        }
        ViewCompat.addAccessibilityAction(this, "Check or uncheck this task") { _, _ ->
            tick(text.lineStart(selectionStart.coerceAtLeast(0)))
        }
        addTextChangedListener(object : TextWatcher {
            private var from = 0
            private var to = 0

            /** What is left of a box that lost a character, from its start. */
            private var broken: IntRange? = null
            private var entered = false

            override fun beforeTextChanged(old: CharSequence, start: Int, count: Int, after: Int) {
                if (quiet) return
                val line = old.lineStart(start)
                val inside = start in line + 1 until line + MARK && old.task(line) != null
                broken = if (inside && after < count) line until start else null
            }

            override fun onTextChanged(new: CharSequence, start: Int, before: Int, count: Int) {
                if (quiet) return
                from = start
                to = start + count
                entered = count == before + 1 && new[to - 1] == '\n'
            }

            override fun afterTextChanged(text: Editable) {
                if (quiet) return
                quietly {
                    broken?.let {
                        text.delete(it.first, it.last + 1)
                        from = it.first
                        to = maxOf(from, to - it.count())
                    }
                    if (entered) carryOn(text)
                    style(from, to)
                }
                size()
                changed(text.toString())
            }

            /** A new line below a task is a task too, and an empty one ends the list. */
            private fun carryOn(text: Editable) {
                val line = text.lineStart(to - 1)
                if (text.task(line) == null) return
                if (to - 1 == line + MARK) {
                    text.delete(line, to)
                    from = line
                    to = line
                } else if (text.task(to) == null) {
                    text.insert(to, NEW_TASK)
                    to += MARK
                }
            }
        })
    }

    private fun sp(size: Float) = TypedValue.applyDimension(TypedValue.COMPLEX_UNIT_SP, size, resources.displayMetrics)

    /** An empty note already has the height of the title it waits for. */
    private fun size() {
        val empty = text.isEmpty()
        setTextSize(TypedValue.COMPLEX_UNIT_PX, if (empty) look.title else look.size)
        typeface = if (empty) look.face else Typeface.DEFAULT
    }

    private inline fun quietly(change: () -> Unit) {
        val before = quiet
        quiet = true
        try {
            change()
        } finally {
            quiet = before
        }
    }

    /** Shows [next], which was not typed here. */
    fun show(next: String) {
        if (text.contentEquals(next)) return
        val at = selectionStart
        quietly {
            setText(next)
            style(0, next.length)
        }
        size()
        setSelection(at.coerceIn(0, next.length))
    }

    /** Adds a task at the cursor, or at the end of a note nobody is typing in. */
    fun addTask() {
        val (at, task) = text.newTask(if (isFocused) selectionEnd else length())
        text.insert(at, task)
        setSelection(at + task.length)
        type()
    }

    /** Starts typing, with the keyboard. */
    fun type() {
        requestFocus()
        post { context.getSystemService(InputMethodManager::class.java)?.showSoftInput(this, 0) }
    }

    /** Ticks or clears the task on the line that starts at [line]. */
    private fun tick(line: Int): Boolean {
        val done = text.task(line) ?: return false
        text.replace(line + 3, line + 4, if (done) " " else "x")
        return true
    }

    private fun style(from: Int, to: Int) {
        val text = text
        var start = text.lineStart(from.coerceIn(0, text.length))
        val last = text.lineEnd(to.coerceIn(0, text.length))
        text.getSpans(start, last, NoteSpan::class.java).forEach(text::removeSpan)
        while (true) {
            val end = text.lineEnd(start)
            val done = text.task(start)
            fun put(span: Any, from: Int) {
                if (end > from) text.setSpan(span, from, end, Spanned.SPAN_EXCLUSIVE_INCLUSIVE)
            }
            if (start == 0 && done == null) put(look.Title(), 0)
            if (done != null) {
                put(look.Task(), start)
                text.setSpan(look.Box(done), start, start + MARK, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE)
                if (done) put(look.Done(), start + MARK)
            }
            if (end >= last) break
            start = end + 1
        }
    }

    override fun onSelectionChanged(start: Int, end: Int) {
        super.onSelectionChanged(start, end)
        // A box is one thing, so the cursor goes around it.
        val text = text ?: return
        fun clear(at: Int): Int {
            val line = text.lineStart(at)
            return if (at > line && at < line + MARK && text.task(line) != null) line + MARK else at
        }
        val from = clear(start)
        val to = clear(end)
        if (from != start || to != end) setSelection(from, to)
    }

    override fun onMeasure(widthMeasureSpec: Int, heightMeasureSpec: Int) {
        val side = maxOf(20 * density, (MeasureSpec.getSize(widthMeasureSpec) - 620 * density) / 2).roundToInt()
        if (side != paddingLeft) setPadding(side, (22 * density).roundToInt(), side, (24 * density).roundToInt())
        super.onMeasure(widthMeasureSpec, heightMeasureSpec)
    }

    /** The room below the last line belongs to the end of the note. */
    override fun getOffsetForPosition(x: Float, y: Float): Int {
        val written = totalPaddingTop + (layout ?: return -1).height
        return if (y > written) length() else super.getOffsetForPosition(x, y)
    }

    /** The start of the line whose box is at this place, or -1. */
    private fun boxAt(x: Float, y: Float): Int {
        val layout = layout ?: return -1
        val inside = (y - totalPaddingTop).roundToInt()
        if (x > totalPaddingLeft + look.gap || inside < 0 || inside > layout.height) return -1
        val start = layout.getLineStart(layout.getLineForVertical(inside))
        return if (text.lineStart(start) == start && text.task(start) != null) start else -1
    }

    override fun onTouchEvent(event: MotionEvent): Boolean {
        when (event.actionMasked) {
            MotionEvent.ACTION_DOWN -> {
                pressed = boxAt(event.x, event.y)
                pressedAt = event.y
            }
            MotionEvent.ACTION_MOVE -> if (abs(event.y - pressedAt) > slop) pressedAt = Float.NaN
            MotionEvent.ACTION_UP -> if (pressed >= 0) {
                if (!pressedAt.isNaN() && boxAt(event.x, event.y) == pressed) {
                    tick(pressed)
                    performClick()
                }
            }
        }
        return pressed >= 0 || super.onTouchEvent(event)
    }
}

/** Marks what [NoteEditor] put on the text, apart from what the keyboard did. */
private interface NoteSpan

/** How the parts of a note look, in pixels. */
private class Look(colors: Palette, private val density: Float, val title: Float, val size: Float) {
    /** From the start of a box to the text of its task. */
    val gap = (37 * density).roundToInt()

    /** Added below each line, for lines 1.55 times as tall as the text. */
    val spacing = size * .37f
    private val room = (9.5f * density).roundToInt()
    private val muted = colors.muted.toArgb()
    private val faint = colors.faint.toArgb()
    private val green = colors.green.toArgb()
    private val onGreen = colors.onGreen.toArgb()
    val face: Typeface = if (Build.VERSION.SDK_INT >= 28) Typeface.create(Typeface.DEFAULT, 600, false) else Typeface.DEFAULT_BOLD
    private val brush = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        strokeCap = Paint.Cap.ROUND
        strokeJoin = Paint.Join.ROUND
    }

    inner class Title : MetricAffectingSpan(), LineHeightSpan, NoteSpan {
        override fun updateMeasureState(paint: TextPaint) {
            paint.textSize = title
            paint.typeface = face
            paint.letterSpacing = -.012f
        }

        override fun updateDrawState(paint: TextPaint) = updateMeasureState(paint)

        override fun chooseHeight(text: CharSequence, start: Int, end: Int, top: Int, y: Int, metrics: Paint.FontMetricsInt) {
            val last = end >= (text as Spanned).getSpanEnd(this)
            val below = if (last) 8 * density else -spacing * .7f
            metrics.descent += below.roundToInt()
            metrics.bottom = metrics.descent
        }
    }

    /** Leaves room around a task for a finger, and keeps its text beside the box. */
    inner class Task : LeadingMarginSpan, LineHeightSpan, NoteSpan {
        override fun getLeadingMargin(first: Boolean) = if (first) 0 else gap

        override fun drawLeadingMargin(
            canvas: Canvas, paint: Paint, x: Int, dir: Int, top: Int, baseline: Int, bottom: Int,
            text: CharSequence, start: Int, end: Int, first: Boolean, layout: Layout?,
        ) = Unit

        override fun chooseHeight(text: CharSequence, start: Int, end: Int, top: Int, y: Int, metrics: Paint.FontMetricsInt) {
            val spanned = text as Spanned
            if (start <= spanned.getSpanStart(this)) {
                metrics.ascent -= room
                metrics.top = metrics.ascent
            }
            if (end >= spanned.getSpanEnd(this)) {
                metrics.descent += (room - spacing).roundToInt()
                metrics.bottom = metrics.descent
            }
        }
    }

    inner class Done : CharacterStyle(), NoteSpan {
        override fun updateDrawState(paint: TextPaint) {
            paint.color = muted
            paint.isStrikeThruText = true
        }
    }

    inner class Box(private val done: Boolean) : ReplacementSpan(), NoteSpan {
        init {
            if (Build.VERSION.SDK_INT >= 30) contentDescription = if (done) "Done: " else "To do: "
        }

        override fun getSize(paint: Paint, text: CharSequence, start: Int, end: Int, metrics: Paint.FontMetricsInt?): Int {
            if (metrics != null) paint.getFontMetricsInt(metrics)
            return gap
        }

        override fun draw(canvas: Canvas, text: CharSequence, start: Int, end: Int, x: Float, top: Int, y: Int, bottom: Int, paint: Paint) {
            val side = 18 * density
            val line = 1.8f * density
            val left = x + line / 2
            val middle = y + (paint.ascent() + paint.descent()) / 2
            val up = middle - side / 2
            brush.strokeWidth = line
            brush.color = if (done) green else faint
            brush.style = if (done) Paint.Style.FILL_AND_STROKE else Paint.Style.STROKE
            canvas.drawRoundRect(left, up, left + side, up + side, 4.5f * density, 4.5f * density, brush)
            if (!done) return
            brush.color = onGreen
            brush.style = Paint.Style.STROKE
            brush.strokeWidth = 2 * density
            val part = side / 18
            canvas.drawLines(
                floatArrayOf(
                    left + 4.5f * part, up + 9.3f * part, left + 7.8f * part, up + 12.6f * part,
                    left + 7.8f * part, up + 12.6f * part, left + 13.6f * part, up + 5.8f * part,
                ),
                brush,
            )
        }
    }
}

/** A cursor as tall as the text, also on the lines of tasks, which are taller. */
private class Caret(color: Int, private val width: Int, private val height: Int, private val tall: Int) : Drawable() {
    private val paint = Paint(Paint.ANTI_ALIAS_FLAG).apply { this.color = color }

    override fun getIntrinsicWidth() = width

    override fun draw(canvas: Canvas) {
        val line = bounds
        val spare = if (line.height() > tall) (line.height() - height) / 2f else 0f
        canvas.drawRoundRect(
            line.left.toFloat(), line.top + spare, line.right.toFloat(), line.bottom - spare, width / 2f, width / 2f, paint,
        )
    }

    override fun setAlpha(alpha: Int) {
        paint.alpha = alpha
    }

    override fun setColorFilter(filter: ColorFilter?) {
        paint.colorFilter = filter
    }

    @Deprecated("Deprecated in Java")
    override fun getOpacity() = PixelFormat.TRANSLUCENT
}

/** Scrolls a [NoteEditor], which takes all of the room even when little is written. */
@SuppressLint("ViewConstructor")
internal class NotePaper(context: Context, val editor: NoteEditor) : ScrollView(context) {
    init {
        isFillViewport = true
        isVerticalScrollBarEnabled = false
        addView(editor, LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.WRAP_CONTENT))
    }
}
