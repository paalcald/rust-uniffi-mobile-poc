package org.example.audiopoc

import java.io.File
import java.nio.ByteBuffer
import java.nio.ByteOrder
import kotlin.math.PI
import kotlin.math.roundToInt
import kotlin.math.sin

/** Minimal PCM WAV writer/reader for generating test inputs and checking outputs. */
object TestWav {
    data class Parsed(val channels: Int, val sampleRate: Int, val bits: Int, val samples: IntArray) {
        val frames get() = samples.size / channels
    }

    /** Writes interleaved integer samples as a canonical PCM WAV. */
    fun write(file: File, channels: Int, sampleRate: Int, bits: Int, samples: IntArray) {
        val bytesPer = bits / 8
        val data = samples.size * bytesPer
        val b = ByteBuffer.allocate(44 + data).order(ByteOrder.LITTLE_ENDIAN)
        b.put("RIFF".toByteArray()).putInt(36 + data).put("WAVE".toByteArray())
        b.put("fmt ".toByteArray()).putInt(16).putShort(1).putShort(channels.toShort())
            .putInt(sampleRate).putInt(sampleRate * channels * bytesPer)
            .putShort((channels * bytesPer).toShort()).putShort(bits.toShort())
        b.put("data".toByteArray()).putInt(data)
        for (s in samples) {
            when (bits) {
                8 -> b.put((s + 128).toByte())
                16 -> b.putShort(s.toShort())
                24 -> { b.put(s.toByte()); b.put((s shr 8).toByte()); b.put((s shr 16).toByte()) }
                else -> error("unsupported bits $bits")
            }
        }
        file.writeBytes(b.array())
    }

    /** Parses a canonical PCM WAV (as written by Rust: 16 or 24-bit). */
    fun read(file: File): Parsed {
        val b = ByteBuffer.wrap(file.readBytes()).order(ByteOrder.LITTLE_ENDIAN)
        require(String(file.readBytes(), 0, 4, Charsets.US_ASCII) == "RIFF") { "not RIFF" }
        var pos = 12
        var channels = 0; var rate = 0; var bits = 0
        while (pos + 8 <= b.limit()) {
            val id = String(b.array(), pos, 4, Charsets.US_ASCII)
            val size = b.getInt(pos + 4)
            if (id == "fmt ") {
                channels = b.getShort(pos + 10).toInt()
                rate = b.getInt(pos + 12)
                bits = b.getShort(pos + 22).toInt()
            } else if (id == "data") {
                val bytesPer = bits / 8
                val n = size / bytesPer
                val out = IntArray(n) { i ->
                    val o = pos + 8 + i * bytesPer
                    when (bits) {
                        16 -> b.getShort(o).toInt()
                        24 -> (b.get(o).toInt() and 0xFF) or ((b.get(o + 1).toInt() and 0xFF) shl 8) or
                            (b.get(o + 2).toInt() shl 16)
                        else -> error("unsupported bits $bits")
                    }
                }
                return Parsed(channels, rate, bits, out)
            }
            pos += 8 + size + (size and 1)
        }
        error("no data chunk")
    }

    /** Stereo sine at `amp` (0..1 of full scale) for `bits`, identical on both channels. */
    fun sine(freq: Double, amp: Double, seconds: Double, rate: Int, bits: Int, channels: Int = 2): IntArray {
        val full = (1 shl (bits - 1)).toDouble()
        val frames = (seconds * rate).toInt()
        return IntArray(frames * channels) { i ->
            (amp * full * sin(2 * PI * freq * (i / channels) / rate)).roundToInt()
        }
    }
}
