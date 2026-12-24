package ca.pyrovision.tv.stream;

import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertTrue;

import org.junit.Test;

import ca.pyrovision.tv.ui.Res;

// source-text: the rows are Views built in code; Focus.lift needs a View
public class MenuFocusTest {
    private static final String OVERLAY = "java/ca/pyrovision/tv/stream/StreamOverlay.java";
    private static final String CARDS = "java/ca/pyrovision/tv/stream/StreamCards.java";

    @Test
    public void menuRowsLift() {
        String body = Res.body(OVERLAY, "private TextView row(Context c)");
        assertTrue(body, body.contains("Focus.lift(r, 1.012f, null)"));
    }

    @Test
    public void pickerValuesLift() {
        String body = Res.body(OVERLAY, "private TextView picker(");
        assertTrue(body, body.contains("Focus.lift(value, 1.03f, null)"));
    }

    @Test
    public void theFullWidthSourceRowLiftsAsARow() {
        assertTrue(Res.text(OVERLAY).contains("Focus.lift(sourceButton, 1.012f, null)"));
    }

    @Test
    public void endStreamLiftsAsARow() {
        assertTrue(Res.text(OVERLAY).contains("Focus.lift(quitButton, 1.012f, null)"));
    }

    // Two rows side by side come or go together: Down reaches the line whichever one it lands on
    @Test
    public void onATvTheKeyboardRowsShareALine() {
        String rows = Res.body(OVERLAY, "private void renderFocusRows()");
        assertTrue(rows, rows.contains("showRow(keyboardButton, keyboardButton, show);"));
        assertTrue(rows, rows.contains("showRow(windowButton, windowButton, show);"));
        assertTrue(rows, rows.contains("focusRow.setVisibility(show ? View.VISIBLE : View.GONE);"));
    }

    @Test
    public void oneDownFromWhatToShowIsResolution() {
        assertTrue(Res.text(OVERLAY).contains("sourceButton.setNextFocusDownId(resButton.getId());"));
    }

    @Test
    public void nothingCutsALiftedPickerValue() {
        String body = Res.body(OVERLAY, "private TextView picker(");
        assertTrue(body, body.contains("col.setClipChildren(false);"));
        assertTrue(body, body.contains("parent.setClipChildren(false);"));
    }

    @Test
    public void cardAnswersLift() {
        String body = Res.body(CARDS, "public void ask(");
        assertTrue(body, body.contains("Focus.lift(b, 1.012f, null)"));
    }

    @Test
    public void nothingReplacesTheListenerFocusLiftSets() {
        for (String path : new String[] {OVERLAY, CARDS}) {
            assertFalse(path, Res.text(path).contains("setOnFocusChangeListener("));
        }
    }
}
