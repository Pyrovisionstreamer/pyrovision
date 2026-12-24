package ca.pyrovision.tv;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertTrue;

import org.junit.Test;

import java.util.ArrayList;
import java.util.Arrays;
import java.util.List;

import ca.pyrovision.tv.ui.Res;

public class PyroStreamStartTest {
    private final List<String> log = new ArrayList<>();
    private final PyroStream.Start start = new PyroStream.Start((started, error) -> log.add(started + " " + error),
            () -> log.add("closed"));

    @Test
    public void aStartCalledOffNeverOpensTheStream() {
        assertTrue(start.pending());
        start.callOff();
        assertFalse(start.pending());
        start.open(() -> log.add("game"));
        start.callOff();
        start.fail("late");
        assertEquals(Arrays.asList("closed", "false null"), log);
    }

    @Test
    public void aStartOpensTheStreamOnce() {
        start.open(() -> log.add("game"));
        start.open(() -> log.add("game"));
        start.callOff();
        assertEquals("Home stopping behind Game changes nothing", Arrays.asList("game", "closed", "true null"), log);
    }

    @Test
    public void aFailureIsReported() {
        start.fail("offline");
        assertEquals(Arrays.asList("closed", "false offline"), log);
    }

    // source-text: activities don't run on the JVM
    @Test
    public void homeCallsTheStartOffWhenLeftAndTakesOneAtATime() {
        String home = "java/ca/pyrovision/tv/HomeActivity.java";
        assertTrue(Res.body(home, "protected void onPause()").contains("launch.callOff()"));
        assertTrue(Res.body(home, "private void startStream(").contains("if (starting) return;"));
        assertTrue(Res.body("java/ca/pyrovision/tv/PyroStream.java", "public static Start start(").contains("start::callOff"));
        assertTrue(Res.body("java/ca/pyrovision/tv/core/utils/SpinnerDialog.java", "public void onCancel(").contains("onCancel.run()"));
    }
}
