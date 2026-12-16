package org.example.audiopoc

import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertThrows
import org.junit.Test
import java.io.ByteArrayInputStream
import java.io.ByteArrayOutputStream

/** JVM unit tests for the bounded staging copy (no Android or native code involved). */
class StagingTest {
    private fun copy(size: Int, max: Long): ByteArray {
        val data = ByteArray(size) { it.toByte() }
        val out = ByteArrayOutputStream()
        Staging.copyAtMost(ByteArrayInputStream(data), out, max)
        return out.toByteArray().also { assertArrayEquals(data, it) }
    }

    @Test fun copiesUpToTheLimit() {
        copy(0, 10)
        copy(10, 10)
        copy(200_000, 200_000) // spans several 64 KiB buffers
    }

    @Test fun failsAsSoonAsTheLimitIsExceeded() {
        assertThrows(FormInput.Invalid::class.java) { copy(11, 10) }
        assertThrows(FormInput.Invalid::class.java) { copy(200_001, 200_000) }
    }
}
