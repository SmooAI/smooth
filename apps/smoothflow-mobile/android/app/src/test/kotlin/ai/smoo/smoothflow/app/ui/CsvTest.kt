package ai.smoo.smoothflow.app.ui

import org.junit.Assert.assertEquals
import org.junit.Test

class CsvTest {
    @Test
    fun plainRowsWithAnyLineEnd() {
        assertEquals(listOf(listOf("a", "b"), listOf("1", ""), listOf("2", "3")), Csv.parse("a,b\r\n1,\n2,3\n"))
    }

    @Test
    fun aQuotedCellHoldsCommasQuotesAndLines() {
        assertEquals(listOf(listOf("x", "a, \"b\"\nc", "y")), Csv.parse("x,\"a, \"\"b\"\"\nc\",y"))
    }

    @Test
    fun oddFilesDontBreakIt() {
        assertEquals(emptyList<List<String>>(), Csv.parse(""))
        assertEquals(listOf(listOf("a")), Csv.parse("\uFEFFa\n\n"))
        assertEquals("a quote inside a cell is only a character", listOf(listOf("5\" pipe", "b")), Csv.parse("5\" pipe,b"))
        assertEquals("a quote that never ends takes the rest", listOf(listOf("a", "b\nc")), Csv.parse("a,\"b\nc"))
    }
}
