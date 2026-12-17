package ca.pyrovision.tv.update;

import android.graphics.Bitmap;

import io.nayuki.qrcodegen.QrCode;

public final class QrImage {
    static final int BORDER = 4;

    private QrImage() {}

    public static QrCode encode(String text) {
        return QrCode.encodeText(text, QrCode.Ecc.MEDIUM);
    }

    public static int sideModules(QrCode qr) {
        return qr.size + 2 * BORDER;
    }

    public static Bitmap bitmap(QrCode qr, int maxPx) {
        int side = sideModules(qr);
        int scale = Math.max(1, maxPx / side);
        int w = side * scale;
        int[] px = new int[w * w];
        for (int y = 0; y < w; y++) {
            for (int x = 0; x < w; x++) {
                boolean dark = qr.getModule(x / scale - BORDER, y / scale - BORDER);
                px[y * w + x] = dark ? 0xFF000000 : 0xFFFFFFFF;
            }
        }
        return Bitmap.createBitmap(px, w, w, Bitmap.Config.ARGB_8888);
    }
}
