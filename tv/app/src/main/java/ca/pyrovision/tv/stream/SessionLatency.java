package ca.pyrovision.tv.stream;

public final class SessionLatency {
    public interface Sink {
        void save(float total, float host, float net, float decode, String resolution, String transport);
    }

    private double sumTotal, sumHost, sumNet, sumDecode;
    private int samples;
    private boolean saved;

    public void add(double total, double host, double net, double decode) {
        samples++;
        sumTotal += total;
        sumHost += Double.isNaN(host) ? 0 : host;
        sumNet += net;
        sumDecode += decode;
    }

    public boolean saveOnce(String resolution, String transport, Sink sink) {
        if (saved || samples == 0) return false;
        saved = true;
        sink.save((float) (sumTotal / samples), (float) (sumHost / samples),
                (float) (sumNet / samples), (float) (sumDecode / samples), resolution, transport);
        return true;
    }
}
