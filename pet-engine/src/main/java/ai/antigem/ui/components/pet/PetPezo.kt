package ai.antigem.ui.components.pet

import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.withTransform
import kotlin.math.cos
import kotlin.math.sin

internal const val PEZO_LEFT_EYE_SIDES = 6
internal const val PEZO_RIGHT_EYE_SIDES = 5

internal const val PEZO_LEFT_EYE_CX = -0.34f
internal const val PEZO_RIGHT_EYE_CX = 0.34f
internal const val PEZO_EYE_CY = -0.09f
internal const val PEZO_EYE_RADIUS = 0.21f

/** Computes regular polygon vertices centered at ([cx], [cy]) with [sides] corners. */
internal fun regularPolygonVertices(
    sides: Int,
    cx: Float,
    cy: Float,
    radius: Float,
    rotationRad: Float = -PI_F / 2f
): List<Pair<Float, Float>> {
    require(sides >= 3) { "Polygon requires at least 3 sides, got $sides" }
    val step = (2f * PI_F) / sides
    return List(sides) { i ->
        val angle = rotationRad + i * step
        Pair(cx + cos(angle) * radius, cy + sin(angle) * radius)
    }
}

/** Maps live Pezo runtime states to the mascot's [Mood]. */
internal fun mapPezoStateToMood(
    isThinking: Boolean,
    needsApproval: Boolean,
    justCompleted: Boolean,
    isIdle: Boolean
): Mood = when {
    needsApproval -> Mood.SURPRISED
    isThinking -> Mood.THINKING
    justCompleted -> Mood.HAPPY
    isIdle -> Mood.SLEEP
    else -> Mood.NORMAL
}

/**
 * Pezo procedural vector mascot: cute rounded chat-bot squircle face with a warm smile and
 * glowing cyan geometric eyes (LEFT eye = 6-sided hexagon, RIGHT eye = 5-sided pentagon).
 * Zero per-frame allocations; inherits [PetSim]'s idle parking after restAfterS.
 */
internal class PezoArt(d: Float, palette: Int) : PetArt(d) {
    private val bodyColors: List<Color>
    private val visorColor: Color
    private val limbColor: Color
    private val ink: Color
    private val eyeCyan: Color
    private val eyeCore: Color

    init {
        when (palette) {
            1 -> {
                bodyColors = listOf(Color(0xFF284852), Color(0xFF173038), Color(0xFF0E1F25))
                visorColor = Color(0xFF0A171C)
                limbColor = Color(0xFF1D3E48)
                ink = Color(0xFF081418)
                eyeCyan = Color(0xFF00E5FF)
                eyeCore = Color(0xFFD6FCFF)
            }
            2 -> {
                bodyColors = listOf(Color(0xFFEAF7FA), Color(0xFFCAE7EE), Color(0xFFA2D2DE))
                visorColor = Color(0xFF122634)
                limbColor = Color(0xFF8ABED0)
                ink = Color(0xFF1A3A4A)
                eyeCyan = Color(0xFF00E5FF)
                eyeCore = Color(0xFFE5FEFF)
            }
            3 -> {
                bodyColors = listOf(Color(0xFF323942), Color(0xFF1F242B), Color(0xFF13171D))
                visorColor = Color(0xFF0D1117)
                limbColor = Color(0xFF262C35)
                ink = Color(0xFF0B0E13)
                eyeCyan = Color(0xFF26F0E8)
                eyeCore = Color(0xFFE0FFFE)
            }
            else -> {
                bodyColors = listOf(Color(0xFF2B3552), Color(0xFF1A2238), Color(0xFF101627))
                visorColor = Color(0xFF0C1220)
                limbColor = Color(0xFF212B45)
                ink = Color(0xFF090D18)
                eyeCyan = Color(0xFF00E5FF)
                eyeCore = Color(0xFFDDFDFF)
            }
        }
    }

    override val face = FaceSpec(
        eyeY = PEZO_EYE_CY,
        eyeDX = PEZO_RIGHT_EYE_CX,
        mouthY = 0.31f,
        headTop = -1.04f,
        ink = ink,
        cheek = Color(0xFF00E5FF),
        tongue = Color(0xFF66F1FF)
    )
    override val sparkleColor = eyeCyan
    override val starColor = eyeCyan
    override val zColor = Color(0xFF80F0FF)

    private val bodyBrush = Brush.verticalGradient(colors = bodyColors, startY = -r, endY = r)
    private val bodyTopLeft = Offset(-0.98f * r, -0.88f * r)
    private val bodySize = Size(1.96f * r, 1.78f * r)
    private val bodyCorner = CornerRadius(0.62f * r, 0.62f * r)

    private val visorTopLeft = Offset(-0.77f * r, -0.53f * r)
    private val visorSize = Size(1.54f * r, 1.06f * r)
    private val visorCorner = CornerRadius(0.38f * r, 0.38f * r)
    private val visorStroke = Stroke(width = 1.4f * d, join = StrokeJoin.Round)
    private val eyeGlowStroke = Stroke(width = 3.2f * d, join = StrokeJoin.Round)
    private val eyeEdgeStroke = Stroke(width = 1.2f * d, join = StrokeJoin.Round)
    private val smileStroke = Stroke(width = 2.1f * d, cap = StrokeCap.Round, join = StrokeJoin.Round)

    // Pre-allocated unit polygons (centered at 0,0) so drawing allocates nothing per frame.
    private val leftHexPath = buildPolygonPath(PEZO_LEFT_EYE_SIDES, PEZO_EYE_RADIUS * r)
    private val rightPentPath = buildPolygonPath(PEZO_RIGHT_EYE_SIDES, PEZO_EYE_RADIUS * r)
    private val antennaPath = Path()
    private val smilePath = Path()
    private val alertHaloStroke = Stroke(width = 1.8f * d, cap = StrokeCap.Round)

    private fun buildPolygonPath(sides: Int, radius: Float): Path = Path().apply {
        val verts = regularPolygonVertices(sides, 0f, 0f, radius)
        verts.forEachIndexed { idx, (vx, vy) ->
            if (idx == 0) moveTo(vx, vy) else lineTo(vx, vy)
        }
        close()
    }

    // ---- signature move: Cyan Pulse ----

    override val specialDur = 1.5f

    override fun specialStart(s: PetSim) {
        s.say(s.lines.special(), 1.5f)
        s.jump(220f)
    }

    override fun specialTick(s: PetSim, prev: Float, t: Float) {
        if (crossed(prev, t, 0.3f)) {
            s.light()
            for (i in 0 until 6) {
                val a = i * (PI_F / 3f)
                s.fx(FX_GLINT, s.x, s.y - s.r * 1.35f + s.hop, cos(a) * 155f, sin(a) * 155f, 0.75f, 4.5f, drag = 2.6f, spin = 180f)
            }
        }
        if (crossed(prev, t, 0.85f)) s.burst(P_SPARKLE, 5)
    }

    override fun crumbs(s: PetSim) {
        s.fxBurst(FX_GLINT, 4, s.x, s.y + s.hop, 85f, 0.5f, 3f)
    }

    override fun DrawScope.drawTreat() {
        drawPath(sparkle, eyeCyan)
        drawPath(sparkle, ink, style = unitOutline)
        drawCircle(eyeCore, radius = 0.22f, center = Offset.Zero)
    }

    // ---- drawing ----

    override fun DrawScope.drawCharacter(s: PetSim, mood: Mood) {
        drawFeet(s, this@PezoArt, limbColor, ink, dx = 0.38f, y = 0.84f, w = 0.36f, h = 0.25f)
        drawArms(
            s, this@PezoArt, mood, limbColor, ink,
            ax = 0.92f, ay = 0.14f, len = 0.38f, thick = 0.24f,
            extra = if (s.trick == Trick.SPECIAL) -65f * sin(s.trickP() * PI_F) else 0f
        )

        // Small side ear nodes for a friendly chat-bot silhouette
        drawRoundRect(
            color = limbColor,
            topLeft = Offset(-1.08f * r, -0.22f * r),
            size = Size(0.22f * r, 0.44f * r),
            cornerRadius = CornerRadius(0.1f * r, 0.1f * r)
        )
        drawRoundRect(
            color = limbColor,
            topLeft = Offset(0.86f * r, -0.22f * r),
            size = Size(0.22f * r, 0.44f * r),
            cornerRadius = CornerRadius(0.1f * r, 0.1f * r)
        )

        // Rounded squircle chat-bot body
        drawRoundRect(brush = bodyBrush, topLeft = bodyTopLeft, size = bodySize, cornerRadius = bodyCorner)
        if (mood == Mood.ANGRY) {
            drawRoundRect(color = Color(0xFFFF4D4D).copy(alpha = 0.22f), topLeft = bodyTopLeft, size = bodySize, cornerRadius = bodyCorner)
        }
        drawRoundRect(color = ink, topLeft = bodyTopLeft, size = bodySize, cornerRadius = bodyCorner, style = outlineStroke)

        // Soft glossy sheen across forehead
        drawOval(Color.White.copy(alpha = 0.24f), topLeft = Offset(-0.62f * r, -0.78f * r), size = Size(0.58f * r, 0.16f * r))

        // Inner dark screen visor framing the glowing cyan geometric eyes & smile
        drawRoundRect(color = visorColor, topLeft = visorTopLeft, size = visorSize, cornerRadius = visorCorner)
        drawRoundRect(color = eyeCyan.copy(alpha = 0.28f), topLeft = visorTopLeft, size = visorSize, cornerRadius = visorCorner, style = visorStroke)

        drawAntenna(s, mood)
        drawPezoFace(s, mood)
    }

    private fun DrawScope.drawAntenna(s: PetSim, mood: Mood) {
        val t = s.animT
        val baseY = -0.88f * r
        val len = 0.42f * r
        val ang = s.antenna.v * (PI_F / 180f)
        val tipX = sin(ang) * len
        val tipY = baseY - cos(ang) * len

        antennaPath.reset()
        antennaPath.moveTo(0f, baseY)
        antennaPath.quadraticTo(sin(ang * 0.4f) * len * 0.5f, baseY - len * 0.55f, tipX, tipY)
        drawPath(antennaPath, ink, style = featureStroke)

        val flare = if (s.trick == Trick.SPECIAL) sin(s.trickP() * PI_F) else 0f
        val pulse = when (mood) {
            Mood.THINKING -> 0.6f + 0.4f * sin(t * 7f)
            Mood.SURPRISED -> 0.9f
            Mood.SLEEP -> 0.22f
            else -> 0.45f + 0.1f * sin(t * 2.2f)
        } + flare * 0.5f

        drawCircle(eyeCyan.copy(alpha = (0.34f * pulse).coerceAtMost(0.75f)), radius = 0.28f * r * (0.9f + pulse * 0.25f), center = Offset(tipX, tipY))
        drawCircle(eyeCyan, radius = 0.115f * r * (1f + flare * 0.4f), center = Offset(tipX, tipY))
        drawCircle(eyeCore, radius = 0.05f * r, center = Offset(tipX - 0.02f * r, tipY - 0.02f * r))

        if (mood == Mood.THINKING) {
            for (i in 0..2) {
                val o = t * 3.1f + i * 2.094f
                drawCircle(eyeCyan.copy(alpha = 0.85f), radius = 0.06f * r, center = Offset(tipX + cos(o) * 0.44f * r, tipY + sin(o) * 0.18f * r))
            }
        }
    }

    private fun DrawScope.drawPezoFace(s: PetSim, mood: Mood) {
        val t = s.animT
        val flare = if (s.trick == Trick.SPECIAL) sin(s.trickP() * PI_F) else 0f
        val eyeY = PEZO_EYE_CY * r
        val leftX = PEZO_LEFT_EYE_CX * r
        val rightX = PEZO_RIGHT_EYE_CX * r

        val scaleBase = when (mood) {
            Mood.SURPRISED -> 1.22f
            Mood.HAPPY, Mood.LOVE -> 1.06f
            Mood.SLEEP -> 0.82f
            else -> 1f
        } + flare * 0.12f

        val blinkScaleY = if (mood == Mood.SLEEP) {
            0.22f
        } else {
            val blink = s.blink.coerceIn(0f, 1f)
            if (blink > 0.01f) (1f - blink * 0.88f).coerceAtLeast(0.12f) else 1f
        }

        val leftRot = when (mood) {
            Mood.THINKING -> t * 55f
            Mood.DIZZY -> t * 180f
            else -> 0f
        }
        val rightRot = when (mood) {
            Mood.THINKING -> -t * 68f
            Mood.DIZZY -> -t * 180f
            else -> 0f
        }

        val glowAlpha = when (mood) {
            Mood.SLEEP -> 0.18f
            Mood.HAPPY, Mood.LOVE, Mood.SURPRISED -> 0.48f
            Mood.THINKING -> 0.36f + 0.14f * sin(t * 6f)
            else -> 0.34f
        }
        val fillAlpha = if (mood == Mood.SLEEP) 0.55f else 1f

        // Surprised alert halo when Pezo Safety Gate awaits user approval
        if (mood == Mood.SURPRISED) {
            drawRoundRect(
                color = eyeCyan.copy(alpha = 0.55f),
                topLeft = Offset(-0.84f * r, -0.60f * r),
                size = Size(1.68f * r, 1.20f * r),
                cornerRadius = CornerRadius(0.42f * r, 0.42f * r),
                style = alertHaloStroke
            )
        }

        // LEFT eye = 6-sided HEXAGON (clearly geometric, glowing cyan)
        drawGeometricEye(
            path = leftHexPath,
            cx = leftX,
            cy = eyeY,
            scaleX = scaleBase,
            scaleY = scaleBase * blinkScaleY,
            rotDeg = leftRot,
            glowAlpha = glowAlpha,
            fillAlpha = fillAlpha
        )

        // RIGHT eye = 5-sided PENTAGON (clearly geometric, glowing cyan)
        drawGeometricEye(
            path = rightPentPath,
            cx = rightX,
            cy = eyeY,
            scaleX = scaleBase,
            scaleY = scaleBase * blinkScaleY,
            rotDeg = rightRot,
            glowAlpha = glowAlpha,
            fillAlpha = fillAlpha
        )

        // Subtle rosy cyan cheek glints when happy/loving
        if (mood == Mood.HAPPY || mood == Mood.LOVE) {
            drawOval(eyeCyan.copy(alpha = 0.24f), topLeft = Offset(-0.62f * r, 0.14f * r), size = Size(0.22f * r, 0.11f * r))
            drawOval(eyeCyan.copy(alpha = 0.24f), topLeft = Offset(0.40f * r, 0.14f * r), size = Size(0.22f * r, 0.11f * r))
        }

        // Warm friendly smile inside visor
        smilePath.reset()
        when (mood) {
            Mood.SURPRISED -> {
                drawCircle(eyeCyan.copy(alpha = 0.9f), radius = 0.095f * r, center = Offset(0f, 0.28f * r), style = smileStroke)
            }
            Mood.SLEEP -> {
                smilePath.moveTo(-0.14f * r, 0.29f * r)
                smilePath.quadraticTo(0f, 0.34f * r, 0.14f * r, 0.29f * r)
                drawPath(smilePath, eyeCyan.copy(alpha = 0.55f), style = smileStroke)
            }
            Mood.THINKING -> {
                smilePath.moveTo(-0.16f * r, 0.30f * r)
                smilePath.quadraticTo(0f, 0.26f * r, 0.16f * r, 0.28f * r)
                drawPath(smilePath, eyeCyan.copy(alpha = 0.92f), style = smileStroke)
            }
            Mood.HAPPY, Mood.LOVE -> {
                smilePath.moveTo(-0.24f * r, 0.23f * r)
                smilePath.quadraticTo(0f, 0.45f * r, 0.24f * r, 0.23f * r)
                drawPath(smilePath, eyeCore.copy(alpha = 0.98f), style = smileStroke)
            }
            Mood.ANGRY -> {
                smilePath.moveTo(-0.18f * r, 0.34f * r)
                smilePath.quadraticTo(0f, 0.24f * r, 0.18f * r, 0.34f * r)
                drawPath(smilePath, eyeCyan.copy(alpha = 0.9f), style = smileStroke)
            }
            else -> {
                smilePath.moveTo(-0.21f * r, 0.25f * r)
                smilePath.quadraticTo(0f, 0.40f * r, 0.21f * r, 0.25f * r)
                drawPath(smilePath, eyeCyan.copy(alpha = 0.95f), style = smileStroke)
            }
        }
    }

    private fun DrawScope.drawGeometricEye(
        path: Path,
        cx: Float,
        cy: Float,
        scaleX: Float,
        scaleY: Float,
        rotDeg: Float,
        glowAlpha: Float,
        fillAlpha: Float
    ) {
        withTransform({
            translate(cx, cy)
            if (rotDeg != 0f) rotate(rotDeg, Offset.Zero)
            scale(scaleX, scaleY, Offset.Zero)
        }) {
            // Soft outer cyan halo
            drawCircle(eyeCyan.copy(alpha = glowAlpha), radius = PEZO_EYE_RADIUS * 1.48f * r, center = Offset.Zero)
            drawPath(path, eyeCyan.copy(alpha = glowAlpha * 0.9f), style = eyeGlowStroke)
            // Crisp cyan polygon fill + bright inner core highlight
            drawPath(path, eyeCyan.copy(alpha = fillAlpha))
            drawPath(path, eyeCore.copy(alpha = fillAlpha * 0.85f), style = eyeEdgeStroke)
            drawCircle(eyeCore.copy(alpha = fillAlpha * 0.72f), radius = PEZO_EYE_RADIUS * 0.24f * r, center = Offset(-0.04f * r, -0.04f * r))
        }
    }
}
