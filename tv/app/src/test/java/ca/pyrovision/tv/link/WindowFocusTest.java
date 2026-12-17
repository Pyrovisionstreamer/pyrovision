package ca.pyrovision.tv.link;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertTrue;
import static org.junit.Assert.fail;

import org.junit.Test;

import ca.pyrovision.tv.link.LinkModels.FocusResult;
import ca.pyrovision.tv.link.WindowFocus.Outcome;

public class WindowFocusTest {

    @Test
    public void bodies() {
        assertEquals("{\"window\":\"current\"}", LinkJson.focusBody(false));
        assertEquals("{\"window\":\"next\"}", LinkJson.focusBody(true));
    }

    @Test
    public void answer() throws Exception {
        FocusResult r = LinkJson.focusResult("{\"focused\":\"foot\",\"windows\":3}");
        assertEquals("foot", r.focused);
        assertEquals(3, r.windows);
    }

    @Test
    public void answerWithFieldsMissingOrExtra() throws Exception {
        FocusResult r = LinkJson.focusResult("{\"windows\":2,\"workspace\":21,\"extra\":{\"a\":[1]}}");
        assertEquals("", r.focused);
        assertEquals(2, r.windows);
        r = LinkJson.focusResult("{\"focused\":\"foot\"}");
        assertEquals("foot", r.focused);
        assertEquals(-1, r.windows);
        r = LinkJson.focusResult("{\"focused\":null,\"windows\":null}");
        assertEquals("", r.focused);
        assertEquals(-1, r.windows);
        r = LinkJson.focusResult("{}");
        assertEquals("", r.focused);
        assertEquals(-1, r.windows);
        r = LinkJson.focusResult("");
        assertEquals(-1, r.windows);
        try {
            LinkJson.focusResult("not json");
            fail();
        } catch (LinkException e) {
            assertEquals(Outcome.FAILED, WindowFocus.afterError(e));
        }
    }

    @Test
    public void decisions() {
        assertEquals(Outcome.CLOSE, WindowFocus.after(false, new FocusResult("foot", 3)));
        assertEquals(Outcome.CLOSE, WindowFocus.after(false, new FocusResult("", 1)));
        assertEquals(Outcome.CLOSE, WindowFocus.after(false, new FocusResult("", 0)));
        assertEquals(Outcome.CLOSE, WindowFocus.after(true, new FocusResult("foot", 2)));
        assertEquals(Outcome.CLOSE, WindowFocus.after(true, new FocusResult("foot", 5)));
        assertEquals(Outcome.ONE_WINDOW, WindowFocus.after(true, new FocusResult("foot", 1)));
        assertEquals(Outcome.ONE_WINDOW, WindowFocus.after(true, new FocusResult("", 0)));
        assertEquals(Outcome.CLOSE, WindowFocus.after(true, new FocusResult("foot", -1)));

        assertEquals(Outcome.HIDE, WindowFocus.afterError(LinkJson.error(404, "")));
        assertEquals(Outcome.HIDE, WindowFocus.afterError(LinkJson.error(404, "{\"error\":\"not_found\",\"message\":\"x\"}")));
        assertEquals(Outcome.FAILED, WindowFocus.afterError(LinkJson.error(409, "{\"error\":\"conflict\",\"message\":\"x\"}")));
        assertEquals(Outcome.FAILED, WindowFocus.afterError(LinkJson.error(500, "{\"error\":\"internal\",\"message\":\"x\"}")));
        assertEquals(Outcome.FAILED, WindowFocus.afterError(LinkJson.error(503, "oops")));
        assertEquals(Outcome.FAILED, WindowFocus.afterError(LinkJson.error(401, "")));
        assertEquals(Outcome.NO_LINK, WindowFocus.afterError(new java.net.ConnectException("refused")));
        assertEquals(Outcome.NO_LINK, WindowFocus.afterError(new java.net.SocketTimeoutException("timeout")));
    }

    @Test
    public void deskMonitorConflictHasItsOwnOutcome() {
        assertEquals(Outcome.DESK_MONITOR, WindowFocus.afterError(LinkJson.error(409,
                "{\"error\":\"conflict\",\"message\":\"The stream shows a monitor at the desk, not the TV display\"}")));
        assertEquals(Outcome.FAILED, WindowFocus.afterError(LinkJson.error(409,
                "{\"error\":\"conflict\",\"message\":\"There's no TV display right now\"}")));
        assertEquals(Outcome.FAILED, WindowFocus.afterError(LinkJson.error(409,
                "{\"error\":\"conflict\",\"message\":\"Couldn't find a stream from this device.\"}")));
        assertEquals(Outcome.FAILED, WindowFocus.afterError(LinkJson.error(409,
                "{\"error\":\"no_session\",\"message\":\"The stream shows a monitor at the desk\"}")));
        assertEquals(Outcome.FAILED, WindowFocus.afterError(LinkJson.error(500,
                "{\"error\":\"conflict\",\"message\":\"The stream shows a monitor at the desk, not the TV display\"}")));
    }

    @Test
    public void rowsHideAfterA404UntilTheNextPairing() {
        WindowFocus f = new WindowFocus();
        assertTrue(f.supported());
        int sent = f.generation();
        f.notFound(sent);
        assertFalse(f.supported());
        f.reset();
        assertTrue(f.supported());
    }

    @Test
    public void a404FromBeforeANewPairingDoesNotCount() {
        WindowFocus f = new WindowFocus();
        int sent = f.generation();
        f.reset();
        f.notFound(sent);
        assertTrue(f.supported());
        f.notFound(f.generation());
        assertFalse(f.supported());
    }
}
