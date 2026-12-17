package ca.pyrovision.tv.ui;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertNotEquals;

import org.junit.Test;

import ca.pyrovision.tv.R;
import ca.pyrovision.tv.ui.PictureTip.Kind;

public class PictureTipTest {
    @Test
    public void gameModeOnlyWhereTheDisplayCanSwitch() {
        assertEquals(Kind.GAME_MODE, PictureTip.choose(false, true, false));
        assertEquals(Kind.GAME_MODE_BY_HAND, PictureTip.choose(false, false, false));
        assertEquals(Kind.PICTURE_SETTINGS, PictureTip.choose(false, false, true));
        assertEquals(Kind.NONE, PictureTip.choose(true, false, false));
        assertEquals(Kind.NONE, PictureTip.choose(true, true, false));
    }

    @Test
    public void eachKindHasItsWords() {
        assertEquals(R.string.pyro_game_mode_title, PictureTip.title(Kind.GAME_MODE));
        assertEquals(R.string.pyro_game_mode_msg, PictureTip.message(Kind.GAME_MODE));
        assertEquals(R.string.pyro_help_delay_game_mode, PictureTip.helpSentence(Kind.GAME_MODE));
        assertEquals(R.string.pyro_picture_tip_title, PictureTip.title(Kind.PICTURE_SETTINGS));
        assertEquals(R.string.pyro_picture_tip_msg, PictureTip.message(Kind.PICTURE_SETTINGS));
        assertEquals(R.string.pyro_help_delay_picture, PictureTip.helpSentence(Kind.PICTURE_SETTINGS));
        assertEquals(R.string.pyro_game_mode_title, PictureTip.title(Kind.GAME_MODE_BY_HAND));
        assertEquals(R.string.pyro_game_mode_by_hand_msg, PictureTip.message(Kind.GAME_MODE_BY_HAND));
        assertEquals(R.string.pyro_help_delay_game_mode, PictureTip.helpSentence(Kind.GAME_MODE_BY_HAND));
        assertNotEquals(PictureTip.title(Kind.GAME_MODE), PictureTip.title(Kind.PICTURE_SETTINGS));
        assertEquals(0, PictureTip.title(Kind.NONE));
        assertEquals(0, PictureTip.message(Kind.NONE));
        assertEquals(0, PictureTip.helpSentence(Kind.NONE));
    }
}
