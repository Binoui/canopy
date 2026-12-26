package dev.binoui.canopy

import androidx.compose.animation.core.CubicBezierEasing
import androidx.compose.material3.ColorScheme
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Typography
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.ReadOnlyComposable
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.compositeOver
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.sp

/** The desktop's colours, from desktop/src/app/chrome/theme.rs, and a few the phone adds. */
@Immutable
internal class Palette(
    val dark: Boolean,
    val bg: Color,
    val text: Color,
    val muted: Color,
    val chrome: Color,
    val line: Color,
    val tile: Color,
    val hover: Color,
    val green: Color,
    val ink: Color,
    val active: Color,
    val faint: Color,
    val danger: Color,
    val voice: Color,
    val waiting: Color,
    /** Lines from a tree's first tab to its linked ones, and between cards on the map. */
    val guide: Color,
    val menu: Color,
    val onGreen: Color,
    /** Laid over the page while the pane is open. */
    val shade: Color,
    /** How dark a shadow gets, from 0 to 1. */
    val cast: Float,
)

private val Dark = Palette(
    dark = true,
    bg = Color(0xff0d1417),
    text = Color(0xffeaf2f1),
    muted = Color(0xffa2b4b8),
    chrome = Color(0xff141e22),
    line = Color(0xff2d3b40),
    tile = Color(0xff1d2a2f),
    hover = Color(0xff26363c),
    green = Color(0xff5cdeae),
    ink = Color(0xff91f0ca),
    active = Color(0xff1b4038),
    faint = Color(0xff81989e),
    danger = Color(0xffffa49b),
    voice = Color(0xffcbb1ff),
    waiting = Color(0xfff6c477),
    guide = Color(0xff4b6064),
    menu = Color(0xff223137),
    onGreen = Color(0xff0b1f19),
    shade = Color(0xb30b1114),
    cast = .2f,
)

private val Light = Palette(
    dark = false,
    bg = Color(0xfffafcfb),
    text = Color(0xff192f32),
    muted = Color(0xff506365),
    chrome = Color(0xffeff4f2),
    line = Color(0xffd1dedb),
    tile = Color(0xffffffff),
    hover = Color(0xffdfe9e7),
    green = Color(0xff087457),
    ink = Color(0xff065e47),
    active = Color(0xffd4efe3),
    faint = Color(0xff667878),
    danger = Color(0xffb13236),
    voice = Color(0xff7042ad),
    waiting = Color(0xff936009),
    guide = Color(0xffa9bcb8),
    menu = Color(0xffffffff),
    onGreen = Color(0xffffffff),
    shade = Color(0xb3eff4f2),
    cast = .07f,
)

/** The same colours under Material's names, for its own components. */
private fun Palette.scheme(other: Palette): ColorScheme {
    fun soft(color: Color) = color.copy(alpha = if (dark) .16f else .12f).compositeOver(tile)
    val base = if (dark) darkColorScheme() else lightColorScheme()
    return base.copy(
        primary = green, onPrimary = onGreen, primaryContainer = active, onPrimaryContainer = ink,
        inversePrimary = other.green,
        secondary = ink, onSecondary = onGreen, secondaryContainer = active, onSecondaryContainer = ink,
        tertiary = voice, onTertiary = bg, tertiaryContainer = soft(voice), onTertiaryContainer = voice,
        background = bg, onBackground = text, surface = bg, onSurface = text,
        surfaceVariant = tile, onSurfaceVariant = muted, surfaceTint = green,
        inverseSurface = text, inverseOnSurface = chrome,
        error = danger, onError = bg, errorContainer = soft(danger), onErrorContainer = danger,
        outline = faint, outlineVariant = line,
        surfaceBright = hover, surfaceDim = bg,
        surfaceContainerLowest = bg, surfaceContainerLow = chrome, surfaceContainer = menu,
        surfaceContainerHigh = tile, surfaceContainerHighest = hover,
    )
}

private val DarkScheme = Dark.scheme(Light)
private val LightScheme = Light.scheme(Dark)

/** Material's text sizes without its letter spacing. */
private val Type = Typography().run {
    fun TextStyle.close() = copy(letterSpacing = 0.sp)
    copy(
        titleMedium = titleMedium.close(), titleSmall = titleSmall.close(),
        bodyLarge = bodyLarge.close(), bodyMedium = bodyMedium.close(), bodySmall = bodySmall.close(),
        labelLarge = labelLarge.close(), labelMedium = labelMedium.close(), labelSmall = labelSmall.close(),
    )
}

private val LocalPalette = staticCompositionLocalOf { Dark }

internal val palette: Palette
    @Composable @ReadOnlyComposable get() = LocalPalette.current

@Composable
internal fun CanopyTheme(darkTheme: Boolean, content: @Composable () -> Unit) {
    CompositionLocalProvider(LocalPalette provides if (darkTheme) Dark else Light) {
        MaterialTheme(if (darkTheme) DarkScheme else LightScheme, typography = Type, content = content)
    }
}

/** Shows text at up to [most] times its size, for a box that cannot grow with it. */
@Composable
internal fun LimitText(most: Float, content: @Composable () -> Unit) {
    val density = LocalDensity.current
    val limited = if (density.fontScale > most) Density(density.density, most) else density
    CompositionLocalProvider(LocalDensity provides limited, content = content)
}

/** Starts at once and settles softly, for anything that slides into place. */
internal val Settle = CubicBezierEasing(.2f, .85f, .25f, 1f)
