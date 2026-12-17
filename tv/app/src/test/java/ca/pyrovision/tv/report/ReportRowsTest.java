package ca.pyrovision.tv.report;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertNull;
import static org.junit.Assert.assertTrue;

import org.junit.Test;

import java.util.ArrayList;
import java.util.List;

import ca.pyrovision.tv.report.ReportRows.Item;
import ca.pyrovision.tv.report.ReportRows.Row;

public class ReportRowsTest {
    private static StreamReport bare() {
        StreamReport r = new StreamReport();
        r.id = "x";
        r.cause = StutterAnalysis.Cause.NETWORK;
        return r;
    }

    private static List<Item> items(List<Row> rows) {
        List<Item> out = new ArrayList<>();
        for (Row r : rows) out.add(r.item);
        return out;
    }

    @Test
    public void aReportWithNoFiguresShowsNoRows() {
        assertTrue(ReportRows.rows(bare(), ReportRows.DETAILS).isEmpty());
        assertTrue(ReportRows.rows(bare(), ReportRows.MAIN).isEmpty());
    }

    @Test
    public void onlyFiguresWithAValueShowInOrder() {
        StreamReport r = bare();
        r.frameLossPct = 4.25f;
        r.decodeMs = 12.4f;
        r.wifiMbps = 144;
        r.seconds = 1500;
        r.stutters = 3;
        assertEquals(java.util.Arrays.asList(Item.LOSS, Item.DECODE, Item.WIFI_RATE, Item.STUTTERS),
                items(ReportRows.rows(r, ReportRows.MAIN)));
        assertEquals(java.util.Arrays.asList(Item.LOSS, Item.WIFI_RATE, Item.DECODE, Item.STUTTERS),
                items(ReportRows.rows(r, ReportRows.DETAILS)));
    }

    @Test
    public void unknownMarkersAreBlankButZeroIsAValue() {
        StreamReport r = bare();
        r.refreshes = -1;
        r.bitrateCuts = -1;
        r.rssiDbm = Integer.MIN_VALUE;
        r.wifiMbps = 0;
        r.lowestKbps = 0;
        r.pcMs = Float.NaN;
        for (Item i : new Item[]{Item.REFRESHES, Item.CUTS, Item.WIFI_SIGNAL, Item.WIFI_RATE, Item.LOW_BITRATE,
                Item.PC, Item.STUTTERS}) {
            assertNull(i.name(), ReportRows.row(r, i));
        }
        r.bitrateCuts = 0;
        r.refreshes = 0;
        r.frameLossPct = 0f;
        assertEquals("0", ReportRows.row(r, Item.CUTS).number);
        assertEquals("0", ReportRows.row(r, Item.REFRESHES).number);
        assertEquals("0.0", ReportRows.row(r, Item.LOSS).number);
    }

    @Test
    public void numbersAndUnits() {
        StreamReport r = bare();
        r.pcMs = 4.26f;
        r.decodeMs = 18.6f;
        r.notShownPct = 12.4f;
        r.rssiDbm = -67;
        r.lowestKbps = 7500;
        r.seconds = 20;
        r.stutters = 2;
        assertEquals("4.3", ReportRows.row(r, Item.PC).number);
        assertEquals(ReportRows.Unit.MS, ReportRows.row(r, Item.PC).unit);
        assertEquals("19", ReportRows.row(r, Item.DECODE).number);
        assertEquals("12", ReportRows.row(r, Item.NOT_SHOWN).number);
        assertEquals(ReportRows.Unit.PCT, ReportRows.row(r, Item.NOT_SHOWN).unit);
        assertEquals("-67", ReportRows.row(r, Item.WIFI_SIGNAL).number);
        assertEquals("7.5", ReportRows.row(r, Item.LOW_BITRATE).number);
        r.lowestKbps = 40_000;
        assertEquals("40", ReportRows.row(r, Item.LOW_BITRATE).number);
        Row s = ReportRows.row(r, Item.STUTTERS);
        assertEquals("2", s.number);
        assertEquals(1, s.minutes);
    }

    @Test
    public void theCausesFiguresAreMarked() {
        StreamReport r = bare();
        r.frameLossPct = 3f;
        r.jitterMs = 9f;
        r.pcMs = 3f;
        assertTrue(ReportRows.row(r, Item.LOSS).cause);
        assertTrue(ReportRows.row(r, Item.JITTER).cause);
        assertFalse(ReportRows.row(r, Item.PC).cause);
        r.cause = StutterAnalysis.Cause.PC;
        assertTrue(ReportRows.row(r, Item.PC).cause);
        assertFalse(ReportRows.row(r, Item.LOSS).cause);
    }

    @Test
    public void everyItemIsInTheDetails() {
        assertEquals(Item.values().length, ReportRows.DETAILS.size());
        assertTrue(ReportRows.DETAILS.containsAll(ReportRows.MAIN));
    }

    @Test
    public void wifiSignalMinus127IsHidden() {
        StreamReport r = bare();
        r.rssiDbm = -127;
        assertNull(ReportRows.row(r, Item.WIFI_SIGNAL));
    }
}
