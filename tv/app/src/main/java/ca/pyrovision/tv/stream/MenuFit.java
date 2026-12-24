package ca.pyrovision.tv.stream;

import java.util.List;

/**
 * How far the stream menu shrinks to fit a TV: first the gaps between its rows, then the padding
 * inside them, then the text. Rows still too tall at the floors scroll.
 */
final class MenuFit {
    static final float MIN_GAPS = 0.4f, MIN_PADS = 0.5f;
    /** The smallest text drawn, in dp: 13sp at the normal text size. */
    static final float MIN_TEXT_DP = 13;
    private static final float TEXT_STEP = 0.02f;

    interface TextHeight {
        /** Large text can wrap, so its height isn't proportional to the scale. */
        float at(float scale);
    }

    static final class Row {
        final float gap, pad;
        final TextHeight text;

        Row(float gap, float pad, TextHeight text) {
            this.gap = gap;
            this.pad = pad;
            this.text = text;
        }
    }

    final float gaps, pads, text;

    private MenuFit(float gaps, float pads, float text) {
        this.gaps = gaps;
        this.pads = pads;
        this.text = text;
    }

    static MenuFit of(float room, float minText, List<Row> rows) {
        float gap = 0, pad = 0;
        for (Row r : rows) {
            gap += r.gap;
            pad += r.pad;
        }
        float text = textHeight(rows, 1);
        if (text + pad + gap * MIN_GAPS <= room) return new MenuFit(share(room - text - pad, gap, MIN_GAPS), 1, 1);
        float scale = 1;
        while (text + pad * MIN_PADS + gap * MIN_GAPS > room && scale > minText) {
            scale = Math.max(minText, scale - TEXT_STEP);
            text = textHeight(rows, scale);
        }
        return new MenuFit(MIN_GAPS, share(room - text - gap * MIN_GAPS, pad, MIN_PADS), scale);
    }

    private static float share(float room, float wanted, float min) {
        return wanted <= 0 ? 1 : Math.max(min, Math.min(1, room / wanted));
    }

    private static float textHeight(List<Row> rows, float scale) {
        float h = 0;
        for (Row r : rows) h += r.text.at(scale);
        return h;
    }

    float height(List<Row> rows) {
        float h = textHeight(rows, text);
        for (Row r : rows) h += r.gap * gaps + r.pad * pads;
        return h;
    }

    boolean same(MenuFit o) {
        return o != null && gaps == o.gaps && pads == o.pads && text == o.text;
    }
}
