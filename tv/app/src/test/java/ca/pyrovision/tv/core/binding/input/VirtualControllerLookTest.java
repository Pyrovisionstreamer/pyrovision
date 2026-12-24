package ca.pyrovision.tv.core.binding.input;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertTrue;

import org.junit.Test;

import ca.pyrovision.tv.ui.Res;

public class VirtualControllerLookTest {
    private static final String SRC =
            Res.text("java/ca/pyrovision/tv/core/binding/input/virtual_controller/VirtualController.java");

    private static void assertHas(String code) {
        assertTrue(code, SRC.contains(code));
    }

    // source-text: the gear is a View added to the stream's frame
    @Test
    public void theGearIsTheHouseIconAtTouchSize() {
        assertHas("context.getDrawable(R.drawable.pyro_ic_settings), margin, margin, 0, 0)");
        assertHas("int buttonSize = context.getResources().getDimensionPixelSize(R.dimen.pyro_touch_target);");
        assertHas("int margin = context.getResources().getDimensionPixelSize(R.dimen.pyro_space_3);");
        assertHas("frame_layout.addView(buttonConfigure, new FrameLayout.LayoutParams(buttonSize, buttonSize));");
        assertFalse(SRC.contains("R.drawable.ic_settings"));
        assertFalse(SRC.contains("heightPixels*0.06f"));
    }

    @Test
    public void theMessagesAreResources() {
        for (String id : new String[] {"pyro_vc_move", "pyro_vc_resize", "pyro_vc_saved"}) {
            assertHas("message = context.getString(R.string." + id + ");");
        }
        assertFalse(SRC.contains("configuration mode"));
        assertEquals("Drag buttons to move them.", Res.value("string", "pyro_vc_move"));
        assertEquals("Drag buttons to resize them.", Res.value("string", "pyro_vc_resize"));
        assertEquals("Button layout saved.", Res.value("string", "pyro_vc_saved"));
    }
}
