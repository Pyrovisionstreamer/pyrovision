package ca.pyrovision.tv.link;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertNotEquals;
import static org.junit.Assert.fail;

import org.json.JSONArray;
import org.json.JSONObject;
import org.junit.Test;

public class PairCodesTest {
    private static byte[] h(JSONObject o, String k) throws Exception {
        return PairCodes.fromHex(o.getString(k));
    }

    @Test
    public void allPairVectors() throws Exception {
        JSONArray pair = LinkTlsTest.vectors().getJSONArray("pair");
        assertEquals(5, pair.length());
        for (int i = 0; i < pair.length(); i++) {
            JSONObject v = pair.getJSONObject(i);
            assertEquals("commit " + i, v.getString("commit"),
                    PairCodes.hex(PairCodes.commit(h(v, "s"), h(v, "cert_c"), h(v, "nh"))));
            assertEquals("code " + i, v.getString("code"),
                    PairCodes.code(h(v, "s"), h(v, "cert_c"), h(v, "nt"), h(v, "nh")));
        }
        // Case 4 is case 1 through a relay: another client certificate gives another code.
        assertNotEquals(pair.getJSONObject(0).getString("code"), PairCodes.code(h(pair.getJSONObject(3), "s"),
                h(pair.getJSONObject(3), "cert_c"), h(pair.getJSONObject(3), "nt"), h(pair.getJSONObject(3), "nh")));
    }

    @Test
    public void proofVector() throws Exception {
        JSONObject v = LinkTlsTest.vectors().getJSONArray("proof").getJSONObject(0);
        byte[] key = PairCodes.tokenSha256(v.getString("token"));
        assertEquals(v.getString("proof"),
                PairCodes.hex(PairCodes.proof(key, h(v, "s"), h(v, "cert_c"), h(v, "nonce"))));
    }

    @Test
    public void refusesValuesThatAreNot32Bytes() {
        byte[] ok = new byte[32];
        try {
            PairCodes.commit(ok, new byte[31], ok);
            fail("a 31-byte cert_c must be refused");
        } catch (IllegalArgumentException expected) {
        }
        try {
            PairCodes.fromHex("ABCD");
            fail("upper-case hex is not what the wire carries");
        } catch (IllegalArgumentException expected) {
        }
    }
}
