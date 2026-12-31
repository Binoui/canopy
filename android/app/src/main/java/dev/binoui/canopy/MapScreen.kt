package dev.binoui.canopy

import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.AnimationState
import androidx.compose.animation.core.VectorConverter
import androidx.compose.animation.core.animateDecay
import androidx.compose.animation.core.tween
import androidx.compose.animation.rememberSplineBasedDecay
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.calculateCentroid
import androidx.compose.foundation.gestures.calculateCentroidSize
import androidx.compose.foundation.gestures.calculatePan
import androidx.compose.foundation.gestures.calculateZoom
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.wrapContentSize
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.draw.drawWithCache
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.PathEffect
import androidx.compose.ui.graphics.PointMode
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.TransformOrigin
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.translate
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.PointerInputScope
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.input.pointer.positionChanged
import androidx.compose.ui.input.pointer.util.VelocityTracker
import androidx.compose.ui.input.pointer.util.addPointerInputChange
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.Velocity
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlin.math.abs
import kotlin.math.roundToInt
import kotlinx.coroutines.Job
import kotlinx.coroutines.launch
import uniffi.canopy_android.FlowCard
import uniffi.canopy_android.FlowMap
import uniffi.canopy_android.Showing
import uniffi.canopy_android.TabKind
import uniffi.canopy_android.TreeId

private const val CARD_WIDTH = 146f
private const val CARD_HEIGHT = 104f
private const val ACROSS = CARD_WIDTH + 38f
private const val DOWN = CARD_HEIGHT + 16f
private const val MARGIN = 20f
private const val CLOSEST = 2f

internal fun FlowMap.scoped(only: TreeId?): FlowMap {
    if (only != tree || session == null) return this
    val inTree = cards.filter { it.tree == tree }
    val start = inTree.minOfOrNull { it.row } ?: 0.0
    return copy(session = null, cards = inTree.map { it.copy(row = it.row - start) })
}

/** The room a map is shown in, in pixels. */
internal data class MapRoom(val width: Float, val height: Float, val density: Float)

/** Where the map's plane starts on screen, in pixels, and how large it is drawn. */
internal data class MapView(val pan: Offset, val zoom: Float)

/** Where the cards of a map go in its plane, from the first page on the left to the last on the right. In pixels. */
internal class MapPlacement(val map: FlowMap, val room: MapRoom) {
    private val density = room.density
    val card = Size(CARD_WIDTH, CARD_HEIGHT) * density
    val plane = Size(
        2 * MARGIN + CARD_WIDTH + ACROSS * (map.cards.maxOfOrNull { it.depth }?.toFloat() ?: 0f),
        2 * MARGIN + CARD_HEIGHT + DOWN * (map.cards.maxOfOrNull { it.row }?.toFloat() ?: 0f),
    ) * density

    /** Lines between cards, with those that lead to the page being read last. */
    val wires: List<Pair<Path, Boolean>> by lazy(LazyThreadSafetyMode.NONE) {
        val cards = map.cards.associateBy { it.visit }
        map.cards.mapNotNull { child ->
            val parent = cards[child.parent] ?: return@mapNotNull null
            val from = at(parent) + Offset(card.width, card.height / 2)
            val to = at(child) + Offset(0f, card.height / 2)
            val middle = (from.x + to.x) / 2
            Path().apply {
                moveTo(from.x, from.y)
                cubicTo(middle, from.y, middle, to.y, to.x, to.y)
            } to (parent.onPath && child.onPath)
        }.sortedBy { (_, lit) -> lit }
    }

    /** The zoom at which all of the map fits. */
    val farthest = minOf(1f, room.width / plane.width, room.height / plane.height)

    fun at(card: FlowCard) = Offset(MARGIN + ACROSS * card.depth.toFloat(), MARGIN + DOWN * card.row.toFloat()) * density

    /** The page being read, in the middle. */
    val home: MapView get() = around(map.cards.find { it.here }, 1f)
    val whole: MapView get() = around(null, farthest)

    private fun around(card: FlowCard?, zoom: Float): MapView {
        val middle = if (card == null) Offset(plane.width, plane.height) / 2f else at(card) + Offset(this.card.width, this.card.height) / 2f
        return clamp(MapView(Offset(room.width, room.height) / 2f - middle * zoom, zoom))
    }

    fun clamp(view: MapView): MapView {
        val zoom = view.zoom.coerceIn(farthest, CLOSEST)
        fun along(pan: Float, length: Float, room: Float): Float {
            val spare = room - length * zoom
            return if (spare >= 0) spare / 2 else pan.coerceIn(spare, 0f)
        }
        return MapView(Offset(along(view.pan.x, plane.width, room.width), along(view.pan.y, plane.height, room.height)), zoom)
    }

    /** [view] moved by [pan] and drawn [zoom] times as large, with the point under [centre] staying there. */
    fun moved(view: MapView, centre: Offset, pan: Offset, zoom: Float): MapView {
        val next = (view.zoom * zoom).coerceIn(farthest, CLOSEST)
        return clamp(MapView(centre + pan - (centre - view.pan) * (next / view.zoom), next))
    }
}

/** The pages of a tree, or of its whole session, and how one led to another. */
@Composable
internal fun MapScreen(chrome: Chrome, placement: MapPlacement?, actions: (FlowCard) -> Unit) {
    val scene = chrome.motion.scene
    val board = scene?.placement ?: placement
    if (board == null) {
        Box(Modifier.fillMaxSize().background(palette.bg), contentAlignment = Alignment.Center) { CircularProgressIndicator() }
        return
    }
    MapBoard(
        board, scene?.view ?: board.clamp(chrome.mapView ?: board.home), chrome.browser.pictures,
        change = { if (!chrome.moving) chrome.mapView = it }, open = chrome::open, actions = actions,
        modifier = if (scene == null) Modifier else Modifier.mapZoom(chrome.motion, scene),
    )
}

@Composable
private fun MapBoard(
    placement: MapPlacement,
    view: MapView,
    pictures: MapPictures,
    change: (MapView) -> Unit,
    open: (FlowCard) -> Unit,
    actions: (FlowCard) -> Unit,
    modifier: Modifier,
) {
    val colors = palette
    val current by rememberUpdatedState(view)
    val scope = rememberCoroutineScope()
    val decay = rememberSplineBasedDecay<Offset>()
    var gliding by remember { mutableStateOf<Job?>(null) }
    Box(
        modifier.fillMaxSize().clipToBounds().background(colors.bg).dots(colors) { current.pan }.pointerInput(placement) {
            moveMap(
                down = { gliding?.cancel() },
                move = { centre, pan, zoom -> change(placement.moved(current, centre, pan, zoom)) },
            ) { velocity ->
                gliding = scope.launch {
                    var last = Offset.Zero
                    AnimationState(Offset.VectorConverter, Offset.Zero, Offset(velocity.x, velocity.y)).animateDecay(decay) {
                        change(placement.moved(current, Offset.Zero, value - last, 1f))
                        last = value
                    }
                }
            }
        },
    ) {
        Box(
            Modifier.wrapContentSize(Alignment.TopStart, unbounded = true)
                .size((placement.plane.width / placement.room.density).dp, (placement.plane.height / placement.room.density).dp)
                .graphicsLayer {
                    transformOrigin = TransformOrigin(0f, 0f)
                    scaleX = current.zoom
                    scaleY = current.zoom
                    translationX = current.pan.x
                    translationY = current.pan.y
                },
        ) {
            Canvas(Modifier.matchParentSize()) {
                for ((path, lit) in placement.wires) {
                    drawPath(path, if (lit) colors.green else colors.guide, style = Stroke((if (lit) 2.6f else 1.8f) * density))
                }
            }
            for (card in placement.map.cards) key(card.visit) {
                val at = placement.at(card)
                MapCard(card, pictures, Modifier.offset { IntOffset(at.x.roundToInt(), at.y.roundToInt()) }, { open(card) }) { actions(card) }
            }
        }
    }
}

/** A grid of dots that moves with what lies on it. */
private fun Modifier.dots(colors: Palette, pan: () -> Offset) = drawWithCache {
    val step = 22.dp.toPx()
    val (columns, rows) = (size.width / step).toInt() to (size.height / step).toInt()
    val points = (-1..rows).flatMap { row -> (-1..columns).map { Offset((it + .5f) * step, (row + .5f) * step) } }
    val color = colors.muted.copy(alpha = .3f)
    onDrawBehind {
        val by = pan()
        translate(by.x.mod(step), by.y.mod(step)) { drawPoints(points, PointMode.Points, color, 2.dp.toPx(), StrokeCap.Round) }
    }
}

/** Follows one finger or two. One that lets go in motion makes the map [glide]. */
private suspend fun PointerInputScope.moveMap(
    down: () -> Unit,
    move: (centre: Offset, pan: Offset, zoom: Float) -> Unit,
    glide: (Velocity) -> Unit,
) = awaitEachGesture {
    val first = awaitFirstDown(requireUnconsumed = false)
    down()
    val speed = VelocityTracker()
    speed.addPointerInputChange(first)
    var moving = false
    var panned = Offset.Zero
    var zoomed = 1f
    while (true) {
        val event = awaitPointerEvent()
        if (event.changes.any { it.isConsumed }) return@awaitEachGesture
        val pan = event.calculatePan()
        val zoom = event.calculateZoom()
        if (!moving) {
            panned += pan
            zoomed *= zoom
            val slop = viewConfiguration.touchSlop
            moving = panned.getDistance() > slop || abs(1 - zoomed) * event.calculateCentroidSize(useCurrent = false) > slop
        }
        if (moving) {
            if (pan != Offset.Zero || zoom != 1f) move(event.calculateCentroid(useCurrent = false), pan, zoom)
            event.changes.forEach { if (it.positionChanged()) it.consume() }
        }
        val change = event.changes.singleOrNull()
        if (change == null) speed.resetTracking() else speed.addPointerInputChange(change)
        if (event.changes.none { it.pressed }) break
    }
    if (moving) glide(speed.calculateVelocity())
}

/** How many lines of a note fit under its title on a card, with text at [scale]. */
internal fun noteLines(scale: Float, closed: Boolean): Int {
    val room = CARD_HEIGHT - 2 * 9 - 18 * scale - 4 - if (closed) 16 * scale + 4 else 0f
    return (room / (16 * scale)).toInt().coerceIn(1, 3)
}

/** A card keeps its size, so its text stops growing with the system's at some point. */
@Composable
private fun MapCard(card: FlowCard, pictures: MapPictures, modifier: Modifier, open: () -> Unit, actions: () -> Unit) = LimitText(1.5f) {
    val colors = palette
    val shape = RoundedCornerShape(14.dp)
    val ink = if (card.here) colors.ink else if (card.open) colors.text else colors.muted
    val soft = if (card.here) colors.ink else colors.muted
    val frame = when {
        card.here -> Modifier.background(colors.active).border(2.dp, colors.green, shape)
        card.open -> Modifier.background(colors.tile).border(1.dp, colors.line, shape)
        else -> Modifier.background(colors.bg).drawBehind {
            val line = 1.dp.toPx()
            drawRoundRect(
                colors.guide, Offset(line / 2, line / 2), Size(size.width - line, size.height - line), CornerRadius(14.dp.toPx()),
                Stroke(line, pathEffect = PathEffect.dashPathEffect(floatArrayOf(4 * line, 3 * line))),
            )
        }
    }
    @Composable
    fun Title(glyph: Glyph? = null) = Row(
        horizontalArrangement = Arrangement.spacedBy(7.dp), verticalAlignment = Alignment.CenterVertically,
    ) {
        if (glyph != null) Mark(glyph, 18.dp, if (card.here || card.open) colors.ink else soft)
        if (card.waiting) Box(Modifier.size(7.dp).background(colors.waiting, CircleShape))
        Text(card.label, color = ink, fontSize = 14.sp, lineHeight = 18.sp, fontWeight = FontWeight.Medium, maxLines = 1, overflow = TextOverflow.Ellipsis)
    }
    Column(
        modifier.size(CARD_WIDTH.dp, CARD_HEIGHT.dp).clip(shape).then(frame)
            .combinedClickable(role = Role.Button, onLongClickLabel = "More", onLongClick = actions, onClick = open)
            .semantics { stateDescription = if (card.here) "Current page" else if (card.waiting) "Not read yet" else if (card.open) "Open" else "Closed" },
    ) {
        val picture = card.picture?.let { pictures.thumbnail(it) }
        when (card.kind) {
            TabKind.WEB -> Column(Modifier.fillMaxSize().padding(horizontal = 11.dp, vertical = 9.dp)) {
                SiteIcon(pictures, card.iconSite, 26.dp)
                Spacer(Modifier.weight(1f))
                Title()
                Text(
                    if (card.open) card.iconSite else "Closed", color = soft, fontSize = 12.sp, lineHeight = 16.sp, maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
            TabKind.NOTE -> Column(Modifier.fillMaxSize().padding(horizontal = 11.dp, vertical = 9.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                Title(Glyph.Note)
                val says = card.excerpt.orEmpty()
                Text(
                    says, Modifier.weight(1f), color = soft, fontSize = 12.sp, lineHeight = 16.sp,
                    maxLines = noteLines(LocalDensity.current.fontScale, !card.open),
                    // A list that goes on needs no dots, which would eat the end of the last item shown.
                    overflow = if ('\n' in says) TextOverflow.Clip else TextOverflow.Ellipsis,
                )
                if (!card.open) Text("Closed", color = soft, fontSize = 12.sp, lineHeight = 16.sp, maxLines = 1)
            }
            TabKind.IMAGE -> {
                if (picture == null) {
                    Spacer(Modifier.weight(1f))
                } else Image(
                    picture.asImageBitmap(), null, Modifier.weight(1f).fillMaxWidth().padding(if (card.here) 2.dp else 1.dp),
                    contentScale = ContentScale.Crop,
                )
                Box(Modifier.padding(horizontal = 11.dp, vertical = 9.dp)) { Title(if (picture == null) Glyph.Image else null) }
            }
        }
    }
}

@Composable
internal fun MapHeader(chrome: Chrome, showing: Showing?, modifier: Modifier = Modifier) {
    val scope = rememberCoroutineScope()
    val shown by chrome.browser.map.collectAsState()
    val map = remember(shown, chrome.treeMap, showing?.tree?.id) {
        shown?.takeIf { it.tree == showing?.tree?.id }?.scoped(chrome.treeMap)
    }
    val room = chrome.mapRoom
    val placement = remember(map, room) { if (map == null || room == null) null else MapPlacement(map, room) }
    TopBar(chrome, modifier) {
        MarkButton(Glyph.Back, "Back to the page", { chrome.goTo(ZoomLevel.Page) }, area = BarButtonArea)
        BarTitle(map?.session ?: showing?.tree?.name.orEmpty(), "Map")
        if (placement != null) {
            val view = placement.clamp(chrome.mapView ?: placement.home)
            val fits = placement.farthest == 1f
            TextButton(
                onClick = {
                    val to = if (view.zoom < 1f || fits) placement.home else placement.whole
                    scope.launch {
                        Animatable(0f).animateTo(1f, tween(260, easing = Settle)) {
                            chrome.mapView = MapView(
                                view.pan + (to.pan - view.pan) * value, view.zoom + (to.zoom - view.zoom) * value,
                            )
                        }
                    }
                },
                enabled = !fits || view.zoom != 1f,
            ) { Text("Fit", color = palette.ink.copy(alpha = if (!fits || view.zoom != 1f) 1f else .38f), fontSize = 15.sp, fontWeight = FontWeight.Medium) }
        }
    }
}
