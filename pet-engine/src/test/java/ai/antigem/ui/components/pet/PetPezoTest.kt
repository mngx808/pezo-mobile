package ai.antigem.ui.components.pet

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class PetPezoTest {
    @Test
    fun pezoIsDefaultPetKind() {
        assertEquals(PetKind.PEZO, PetKind.of(null))
        assertEquals(PetKind.PEZO, PetKind.of(""))
        assertEquals(PetKind.PEZO, PetKind.of("pezo"))
        assertEquals(PetKind.PEZO, PetKind.of("unknown-id"))
    }

    @Test
    fun leftEyeIsHexagonAndRightEyeIsPentagon() {
        assertEquals(6, PEZO_LEFT_EYE_SIDES)
        assertEquals(5, PEZO_RIGHT_EYE_SIDES)

        val leftVertices = regularPolygonVertices(
            sides = PEZO_LEFT_EYE_SIDES,
            cx = PEZO_LEFT_EYE_CX,
            cy = PEZO_EYE_CY,
            radius = PEZO_EYE_RADIUS
        )
        assertEquals(6, leftVertices.size)
        assertEquals(6, leftVertices.distinct().size)
        assertTrue("All left-eye vertices must lie on left side (x < 0)", leftVertices.all { it.first < 0f })

        val rightVertices = regularPolygonVertices(
            sides = PEZO_RIGHT_EYE_SIDES,
            cx = PEZO_RIGHT_EYE_CX,
            cy = PEZO_EYE_CY,
            radius = PEZO_EYE_RADIUS
        )
        assertEquals(5, rightVertices.size)
        assertEquals(5, rightVertices.distinct().size)
        assertTrue("All right-eye vertices must lie on right side (x > 0)", rightVertices.all { it.first > 0f })
    }

    @Test
    fun runtimeStatesMapToExpectedMoods() {
        assertEquals(Mood.SURPRISED, mapPezoStateToMood(isThinking = true, needsApproval = true, justCompleted = false, isIdle = false))
        assertEquals(Mood.THINKING, mapPezoStateToMood(isThinking = true, needsApproval = false, justCompleted = false, isIdle = false))
        assertEquals(Mood.HAPPY, mapPezoStateToMood(isThinking = false, needsApproval = false, justCompleted = true, isIdle = false))
        assertEquals(Mood.SLEEP, mapPezoStateToMood(isThinking = false, needsApproval = false, justCompleted = false, isIdle = true))
        assertEquals(Mood.NORMAL, mapPezoStateToMood(isThinking = false, needsApproval = false, justCompleted = false, isIdle = false))
    }
}
