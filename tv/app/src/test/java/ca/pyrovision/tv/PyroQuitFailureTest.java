package ca.pyrovision.tv;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertTrue;

import org.junit.Test;

import ca.pyrovision.tv.link.LinkException;
import ca.pyrovision.tv.ui.Res;

public class PyroQuitFailureTest {
    @Test
    public void theHostsTwoRefusalsKeepTheirOwnWords() {
        assertEquals(R.string.pyro_quit_none,
                PyroStream.quitFailure(new LinkException(409, "no_session", "Nothing is streaming")));
        assertEquals(R.string.pyro_quit_not_own, PyroStream.quitFailure(
                new LinkException(409, "conflict", "Couldn't find a stream from this device to end.")));
    }

    @Test
    public void anythingElseIsAPlainFailure() {
        assertEquals(R.string.pyro_quit_failed, PyroStream.quitFailure(new LinkException(503, "busy", "HTTP 503")));
        assertEquals(R.string.pyro_quit_failed, PyroStream.quitFailure(new LinkException(0, "x", "x")));
        assertEquals(R.string.pyro_quit_failed,
                PyroStream.quitFailure(new java.net.SocketTimeoutException("timeout")));
    }

    // source-text: the toast is shown by an Activity
    @Test
    public void homesToastHasNoRawError() {
        String home = Res.text("java/ca/pyrovision/tv/HomeActivity.java");
        int log = home.indexOf("End stream failed: ");
        assertTrue(log >= 0);
        String onError = home.substring(log, home.indexOf("\n                    }", log));
        assertTrue(onError, onError.contains(
                "Toast.makeText(HomeActivity.this, PyroStream.quitFailure(e), Toast.LENGTH_LONG).show();"));
        assertFalse(onError, onError.contains("getMessage()"));
    }
}
