package app.brim.companion

import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import kotlin.random.Random

class WireTest {
  /** The same vector is in Brim's `wire.rs`. */
  @Test
  fun chunkMatchesBrim() {
    val frame = Wire.chunk(0x01020304, 0x05060708090A0B0CL, "hi".toByteArray())
    assertArrayEquals(byteArrayOf(1, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 'h'.code.toByte(), 'i'.code.toByte()), frame)
  }

  @Test
  fun chunksRoundTrip() {
    val r = Random(7)
    repeat(2000) {
      val id = r.nextInt()
      val offset = r.nextLong()
      val data = r.nextBytes(r.nextInt(3000))
      // Only the first `length` bytes of the buffer go, as when a read comes up short.
      val length = r.nextInt(data.size + 1)
      val (gotId, gotOffset, gotData) = Wire.parseChunk(Wire.chunk(id, offset, data, length))!!
      assertEquals(id, gotId)
      assertEquals(offset, gotOffset)
      assertArrayEquals(data.copyOf(length), gotData)
    }
  }

  @Test
  fun speaksVersion3WithPrimary() {
    // org.json is only a stub off the phone, so the `primary` message itself is checked by fake-phone.
    assertEquals(3, Wire.VERSION)
    assertTrue("primary" in Wire.CAPS)
  }

  @Test
  fun jsonIsNotAChunk() {
    assertNull(Wire.parseChunk("""{"t":"ping"}""".toByteArray()))
    assertNull(Wire.parseChunk(ByteArray(12) { 1 }))
  }

  @Test
  fun clipTextIsCutOnACharacter() {
    assertNull(Wire.clipText(" \n"))
    assertEquals("hello", Wire.clipText("hello"))
    val cut = Wire.clipText("é".repeat(Wire.CLIP_MAX))!!
    assertTrue(cut.toByteArray().size <= Wire.CLIP_MAX)
    assertTrue(cut.all { it == 'é' })
    // Four bytes each: the cut never splits one.
    val emoji = Wire.clipText("😀".repeat(Wire.CLIP_MAX / 3))!!
    assertTrue(emoji.toByteArray().size <= Wire.CLIP_MAX)
    assertTrue(emoji.codePoints().allMatch { it == 0x1F600 })
  }
}
