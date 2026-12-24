package ca.pyrovision.tv.ui;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertTrue;

import ca.pyrovision.tv.R;
import ca.pyrovision.tv.settings.Caps;

import org.junit.Test;

public class TouchUiTest {
    private static final boolean FIRE_TV = Caps.fireTv().touchOnly();
    private static final boolean PHONE = Caps.everything().touchOnly();

    @Test
    public void onlyATouchScreenThatIsNotATvIsTouchOnly() {
        assertFalse(FIRE_TV);
        assertTrue(PHONE);
        assertFalse(TouchUi.touchOnly(false, false));
        assertFalse(TouchUi.touchOnly(true, true));
        assertFalse(TouchUi.touchOnly(false, true));
        assertTrue(TouchUi.touchOnly(true, false));
    }

    @Test
    public void theFireTvKeepsTheRemoteWords() {
        assertEquals(R.string.pyro_settings_hint, TouchUi.settingsHint(FIRE_TV));
        assertEquals(R.string.pyro_settings_slider_hint, TouchUi.sliderHint(FIRE_TV));
        assertEquals(R.string.pyro_menu_rename_hint, TouchUi.renameHint(FIRE_TV));
        assertEquals(R.string.pyro_menu_quit_help, TouchUi.quitHelp(FIRE_TV));
        assertEquals(R.string.pyro_help_stream_menu, TouchUi.helpStreamMenu(FIRE_TV));
        assertEquals(R.string.pyro_quit_shared_msg, TouchUi.quitSharedMsg(FIRE_TV));
        assertEquals(R.string.pyro_quit_shared_msg_unnamed, TouchUi.quitSharedMsgUnnamed(FIRE_TV));
    }

    @Test
    public void aPhoneGetsTouchWords() {
        assertEquals(R.string.pyro_settings_hint_touch, TouchUi.settingsHint(PHONE));
        assertEquals(R.string.pyro_settings_slider_hint_touch, TouchUi.sliderHint(PHONE));
        assertEquals(R.string.pyro_menu_rename_hint_touch, TouchUi.renameHint(PHONE));
        assertEquals(R.string.pyro_menu_quit_help_touch, TouchUi.quitHelp(PHONE));
        assertEquals(R.string.pyro_help_stream_menu_touch, TouchUi.helpStreamMenu(PHONE));
        assertEquals(R.string.pyro_quit_shared_msg_touch, TouchUi.quitSharedMsg(PHONE));
        assertEquals(R.string.pyro_quit_shared_msg_unnamed_touch, TouchUi.quitSharedMsgUnnamed(PHONE));
    }

    @Test
    public void settingsHelpIsAlwaysShownOnlyOnTouch() {
        assertFalse(TouchUi.alwaysShowHelp(FIRE_TV));
        assertTrue(TouchUi.alwaysShowHelp(PHONE));
    }

    @Test
    public void theStreamMenuButtonIsForPhonesWithoutTheTvControls() {
        assertFalse(TouchUi.streamMenuButton(FIRE_TV, false));
        assertTrue(TouchUi.streamMenuButton(PHONE, false));
        assertFalse(TouchUi.streamMenuButton(PHONE, true));
    }

    @Test
    public void theOnScreenKeyboardRowIsForTouchDevicesOnly() {
        assertTrue(TouchUi.onScreenKeyboardRow(PHONE));
        assertFalse(TouchUi.onScreenKeyboardRow(FIRE_TV));
        assertFalse(TouchUi.onScreenKeyboardRow(TouchUi.touchOnly(false, false)));
        assertFalse(TouchUi.onScreenKeyboardRow(TouchUi.touchOnly(true, true)));
    }

    @Test
    public void fingerSizeLeavesTheTvAlone() {
        TouchUi.fingerSize(null, false);
    }
}
