package ai.smoo.smoothflow.app.screen

/** The little that Android's decoder wants to be told about HEVC beforehand. */
internal object Hevc {
    private val START = byteArrayOf(0, 0, 0, 1)

    /** Units with a start code before each, as Android wants them. */
    fun withStarts(units: List<ByteArray>): ByteArray = units.fold(ByteArray(0)) { all, u -> all + START + u }

    /** Four bytes of length before each unit become a start code, which is as long. null when they don't add up. */
    fun withStarts(lengthed: ByteArray): ByteArray? {
        if (lengthed.isEmpty()) return null
        val out = lengthed.copyOf()
        var at = 0
        while (at < out.size) {
            if (out.size - at < 4) return null
            val n = (0 until 4).fold(0L) { v, i -> v shl 8 or (lengthed[at + i].toLong() and 0xFF) }
            if (n == 0L || n > out.size - at - 4) return null
            START.copyInto(out, at)
            at += 4 + n.toInt()
        }
        return out
    }

    /** Width and height in pixels, from the SPS among [parameters]; null when there is none to read. */
    fun size(parameters: List<ByteArray>): Pair<Int, Int>? {
        val sps = parameters.firstOrNull(::isSps) ?: return null
        return runCatching { size(Bits(unescaped(sps.copyOfRange(2, sps.size)))).first.takeIf { it.first in 1..MOST && it.second in 1..MOST } }.getOrNull()
    }

    /**
     * Apple's encoder announces that two pictures may come out of order, though it is told not to do
     * that and doesn't. A decoder that believes it holds every picture back until two more came, and
     * the last one of a still screen for good. So this says that none does.
     */
    fun inOrder(parameters: List<ByteArray>): List<ByteArray> = parameters.map { p -> if (isSps(p)) runCatching { inOrder(p) }.getOrDefault(p) else p }

    private fun inOrder(sps: ByteArray): ByteArray {
        val bytes = unescaped(sps.copyOfRange(2, sps.size))
        val bits = Bits(bytes)
        val layers = size(bits).second
        if (bits.take(1) == 1) repeat(4) { bits.golomb() }
        // The depth of the colours, twice, and the size of a picture's count.
        repeat(3) { bits.golomb() }
        val all = bytes.joinToString("") { (it.toInt() and 0xFF).toString(2).padStart(8, '0') }
        val out = StringBuilder()
        var copied = 0
        val times = if (bits.take(1) == 1) layers + 1 else 1
        repeat(times) {
            // What it keeps, then how many are out of order, then how long that may take.
            bits.golomb()
            out.append(all, copied, bits.at).append('1')
            bits.golomb()
            copied = bits.at
            bits.golomb()
        }
        // The last one in it only marks the end.
        out.append(all, copied, all.lastIndexOf('1') + 1)
        while (out.length % 8 != 0) out.append('0')
        return sps.copyOf(2) + escaped(out.chunked(8) { it.toString().toInt(2).toByte() })
    }

    private fun isSps(unit: ByteArray) = unit.size > 2 && (unit[0].toInt() shr 1 and 0x3F) == 33

    /** And how many layers there are besides the first. */
    private fun size(bits: Bits): Pair<Pair<Int, Int>, Int> {
        bits.skip(4)
        val layers = bits.take(3)
        bits.skip(1)
        // The profile: 88 bits and the level.
        bits.skip(96)
        if (layers > 0) {
            val has = List(layers) { bits.take(1) to bits.take(1) }
            bits.skip(2 * (8 - layers))
            has.forEach { (profile, level) -> bits.skip(88 * profile + 8 * level) }
        }
        bits.golomb()
        if (bits.golomb() == 3) bits.skip(1)
        return bits.golomb() to bits.golomb() to layers
    }

    private fun escaped(b: List<Byte>): ByteArray {
        val out = ArrayList<Byte>(b.size + 4)
        var zeros = 0
        for (x in b) {
            if (zeros >= 2 && x in 0..3) {
                out += 3
                zeros = 0
            }
            out += x
            zeros = if (x == 0.toByte()) zeros + 1 else 0
        }
        return out.toByteArray()
    }

    /** Without the threes that keep start codes out of a unit. */
    private fun unescaped(b: ByteArray): ByteArray {
        val out = ArrayList<Byte>(b.size)
        var zeros = 0
        for (x in b) {
            if (zeros >= 2 && x == 3.toByte()) {
                zeros = 0
                continue
            }
            zeros = if (x == 0.toByte()) zeros + 1 else 0
            out += x
        }
        return out.toByteArray()
    }

    private class Bits(private val bytes: ByteArray) {
        var at = 0
            private set

        fun take(n: Int): Int = (0 until n).fold(0) { v, _ -> (v shl 1 or (bytes[at / 8].toInt() shr (7 - at % 8) and 1)).also { at++ } }
        fun skip(n: Int) { at += n }

        fun golomb(): Int {
            var zeros = 0
            while (take(1) == 0) check(++zeros < 31)
            return (1 shl zeros) - 1 + take(zeros)
        }
    }

    private const val MOST = 8192
}
