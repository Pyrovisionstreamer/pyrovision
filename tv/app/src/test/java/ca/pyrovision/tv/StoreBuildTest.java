package ca.pyrovision.tv;

import static org.junit.Assert.assertEquals;

import org.junit.Test;

public class StoreBuildTest {
    @Test
    public void updateNoticesFollowTheStoreProperty() {
        String store = System.getProperty("pyro.store", "");
        assertEquals("pyro.store='" + store + "'", !"play".equals(store), BuildConfig.UPDATE_NOTICES);
    }
}
