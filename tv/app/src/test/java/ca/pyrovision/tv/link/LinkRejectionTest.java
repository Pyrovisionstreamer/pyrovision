package ca.pyrovision.tv.link;

import org.junit.Test;

import static ca.pyrovision.tv.link.LinkRejection.Verdict.CHECK_AGAIN;
import static ca.pyrovision.tv.link.LinkRejection.Verdict.FORGET;
import static ca.pyrovision.tv.link.LinkRejection.Verdict.KEEP;
import static ca.pyrovision.tv.link.LinkRejection.Verdict.PAIR_AGAIN;
import static org.junit.Assert.assertEquals;

public class LinkRejectionTest {
    private static final String OURS = "5f0c-ours";
    private static final String OTHER = "9a1b-other";
    private static final long SEARCHING = LinkRejection.PAIR_AGAIN_MS;

    @Test
    public void anotherHostAtTheAddressKeepsThePairing() {
        assertEquals(KEEP, LinkRejection.judge(OURS, OTHER, -1, 0, SEARCHING));
        assertEquals(KEEP, LinkRejection.judge(OURS, OTHER, -1, 9 * 60_000, SEARCHING));
    }

    @Test
    public void anotherHostForTenMinutesSuggestsPairingAgain() {
        assertEquals(PAIR_AGAIN, LinkRejection.judge(OURS, OTHER, -1, LinkRejection.PAIR_AGAIN_MS, SEARCHING));
        assertEquals(PAIR_AGAIN, LinkRejection.judge(OURS, OTHER, 60_000, 3_600_000, SEARCHING));
    }

    @Test
    public void pairAgainNeedsTheSearchToHaveRunToo() {
        assertEquals(KEEP, LinkRejection.judge(OURS, OTHER, -1, LinkRejection.PAIR_AGAIN_MS, 30_000));
        assertEquals(KEEP, LinkRejection.judge(OURS, OTHER, -1, LinkRejection.PAIR_AGAIN_MS, -1));
        assertEquals(PAIR_AGAIN, LinkRejection.judge(OURS, OTHER, -1, LinkRejection.PAIR_AGAIN_MS,
                LinkRejection.PAIR_AGAIN_MS));
    }

    @Test
    public void noAnswerKeepsThePairing() {
        assertEquals(KEEP, LinkRejection.judge(OURS, null, 60_000, -1, SEARCHING));
        assertEquals(KEEP, LinkRejection.judge(null, null, 60_000, -1, SEARCHING));
    }

    @Test
    public void ourHostMustRefuseTwiceThirtySecondsApart() {
        assertEquals(CHECK_AGAIN, LinkRejection.judge(OURS, OURS, -1, -1, SEARCHING));
        assertEquals(CHECK_AGAIN, LinkRejection.judge(OURS, OURS, 10_000, -1, SEARCHING));
        assertEquals(FORGET, LinkRejection.judge(OURS, OURS, LinkRejection.CONFIRM_MS, -1, SEARCHING));
        assertEquals(FORGET, LinkRejection.judge(OURS, OURS, 120_000, -1, SEARCHING));
    }

    @Test
    public void aPairingWithoutAnIdUsesTheSameConfirmation() {
        assertEquals(CHECK_AGAIN, LinkRejection.judge(null, OTHER, -1, -1, SEARCHING));
        assertEquals(CHECK_AGAIN, LinkRejection.judge("", OTHER, 10_000, -1, SEARCHING));
        assertEquals(FORGET, LinkRejection.judge("", OTHER, LinkRejection.CONFIRM_MS, -1, SEARCHING));
    }

    @Test
    public void retryAfterSetsTheNextLook() {
        assertEquals(LinkRejection.CONFIRM_MS, LinkRejection.nextCheckMs(-1));
        assertEquals(LinkRejection.CONFIRM_MS, LinkRejection.nextCheckMs(5));
        assertEquals(120_000, LinkRejection.nextCheckMs(120));
        assertEquals(600_000, LinkRejection.nextCheckMs(86_400));
    }
}
