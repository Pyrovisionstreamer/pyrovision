package ca.pyrovision.tv.core.preferences;

import static org.junit.Assert.assertArrayEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertTrue;

import org.junit.Test;
import org.w3c.dom.Element;
import org.w3c.dom.NodeList;

import java.io.File;
import java.util.ArrayList;
import java.util.List;

import javax.xml.parsers.DocumentBuilderFactory;

public class LanguageOfferedTest {
    static String[] offered() throws Exception {
        NodeList arrays = DocumentBuilderFactory.newInstance().newDocumentBuilder()
                .parse(new File("src/main/res/values/arrays.xml")).getElementsByTagName("string-array");
        for (int i = 0; i < arrays.getLength(); i++) {
            Element a = (Element) arrays.item(i);
            if (!a.getAttribute("name").equals("language_values")) continue;
            List<String> out = new ArrayList<>();
            NodeList items = a.getElementsByTagName("item");
            for (int j = 0; j < items.getLength(); j++) out.add(items.item(j).getTextContent().trim());
            return out.toArray(new String[0]);
        }
        throw new AssertionError("no language_values in arrays.xml");
    }

    @Test
    public void theAppOffersTheTvsLanguageAndEnglish() throws Exception {
        assertArrayEquals(new String[]{PreferenceConfiguration.DEFAULT_LANGUAGE, "en"}, offered());
    }

    @Test
    public void defaultAndEnglishStay() throws Exception {
        String[] offered = offered();
        assertTrue(PreferenceConfiguration.languageOffered("default", offered));
        assertTrue(PreferenceConfiguration.languageOffered(null, offered));
        assertTrue(PreferenceConfiguration.languageOffered("", offered));
        assertTrue(PreferenceConfiguration.languageOffered("en", offered));
        assertTrue(PreferenceConfiguration.languageOffered("en-GB", offered));
        assertTrue(PreferenceConfiguration.languageOffered("en-US", offered));
    }

    @Test
    public void theOldTranslationsGoBackToTheTvsLanguage() throws Exception {
        String[] offered = offered();
        for (String tag : new String[]{"fr", "de", "it", "ja", "zh-CN", "zh-TW", "nb-NO", "pt-BR", "iw", "in",
                "fr-CA", "zh-Hans-CN"}) {
            assertFalse(tag, PreferenceConfiguration.languageOffered(tag, offered));
        }
    }
}
