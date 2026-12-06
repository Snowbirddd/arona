package dev.arona.browser

import androidx.compose.animation.core.CubicBezierEasing
import androidx.compose.animation.core.SpringSpec
import androidx.compose.animation.core.spring
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.lerp
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.animation.core.animateFloatAsState

/** Orbit-inspired dark glass surface tokens matching desktop `theme_util.rs`. */
val OrbitGlass = Color(0x0FFFFFFF)
val OrbitGlassHover = Color(0x1AFFFFFF)
val OrbitGlassActive = Color(0x24FFFFFF)
val OrbitStroke = Color(0x17FFFFFF)
val OrbitHighlight = Color(0x21FFFFFF)
val OrbitFloatingBg = Color(0xEE14161C)
val OrbitMenuBg = Color(0xFA171920)

/** Orbit's cubic ease-out curve for 280ms Space switches. */
val OrbitEaseOutCubic = CubicBezierEasing(0.33f, 1f, 0.68f, 1f)

/** Orbit's underdamped "poured" spring (`dampingRatio = 0.76`) for floating surfaces. */
fun <T> orbitPouredSpring(): SpringSpec<T> = spring(
    dampingRatio = 0.76f,
    stiffness = 438f,
)

private fun isPureBlack(c: Color): Boolean = c.red < 0.01f && c.green < 0.01f && c.blue < 0.01f

private fun darkenColor(c: Color, amount: Float): Color {
    val f = (1f - amount.coerceIn(0f, 1f)).coerceIn(0f, 1f)
    return Color(c.red * f, c.green * f, c.blue * f, c.alpha)
}

/**
 * Orbit's 150-degree Space backdrop linear gradient + soft radial top-left ambient accent glow.
 * Preserves pure `#000000` Obsidian Black untouched for AMOLED screens.
 */
fun Modifier.orbitSpaceBackdrop(frameBg: Color, accent: Color): Modifier = drawBehind {
    if (isPureBlack(frameBg)) {
        drawRect(color = frameBg)
        return@drawBehind
    }
    val top = lerp(frameBg, accent, 0.14f)
    val bottom = darkenColor(frameBg, 0.22f)
    drawRect(
        brush = Brush.linearGradient(
            colors = listOf(top, bottom),
            start = Offset(0f, 0f),
            end = Offset(size.width * 0.58f, size.height),
        ),
    )
    drawRect(
        brush = Brush.radialGradient(
            colors = listOf(accent.copy(alpha = 0.15f), Color.Transparent),
            center = Offset(size.width * 0.08f, size.height * 0.05f),
            radius = size.maxDimension * 0.62f,
        ),
    )
}

/** Draws Orbit's 1px inset top rim highlight along the upper edge of a glass surface. */
fun Modifier.orbitTopRim(cornerRadius: Dp = 10.dp): Modifier = drawWithContent {
    drawContent()
    val r = cornerRadius.toPx()
    val insetX = r.coerceAtMost(size.width * 0.25f)
    drawLine(
        color = OrbitHighlight,
        start = Offset(insetX, 1f),
        end = Offset((size.width - insetX).coerceAtLeast(insetX), 1f),
        strokeWidth = 1.25f,
    )
}

/** Subtle poured-spring entrance transform for floating dialogs (Command Bar, Site Info, Boost Studio). */
@Composable
fun Modifier.orbitPouredEntrance(): Modifier {
    var shown by remember { mutableStateOf(false) }
    LaunchedEffect(Unit) { shown = true }
    val progress by animateFloatAsState(
        targetValue = if (shown) 1f else 0f,
        animationSpec = orbitPouredSpring(),
        label = "orbit_poured_entrance",
    )
    return this.graphicsLayer {
        alpha = progress.coerceIn(0f, 1f)
        translationY = (1f - progress) * -22f
        val s = 0.96f + 0.04f * progress
        scaleX = s
        scaleY = s
    }
}
