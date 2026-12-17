package ca.pyrovision.tv.link;

import java.io.IOException;
import java.net.ProtocolException;

import okhttp3.Interceptor;
import okhttp3.Request;
import okhttp3.Response;
import okio.Buffer;
import okio.ForwardingSource;
import okio.Sink;
import okio.Source;

final class EventSocketCap implements Interceptor {
    static final String EXTENSIONS = "Sec-WebSocket-Extensions";
    static final long MAX_MESSAGE_BYTES = 64 * 1024;

    static final class OversizedMessage extends ProtocolException {
        OversizedMessage(long max) {
            super("event message over " + max + " bytes");
        }
    }

    private final long maxMessageBytes;

    EventSocketCap() {
        this(MAX_MESSAGE_BYTES);
    }

    EventSocketCap(long maxMessageBytes) {
        this.maxMessageBytes = maxMessageBytes;
    }

    @Override
    public Response intercept(Chain chain) throws IOException {
        Request request = chain.request().newBuilder().removeHeader(EXTENSIONS).build();
        Response response = chain.proceed(request);
        if (response.code() != 101) return response;
        Response.Builder b = response.newBuilder().removeHeader(EXTENSIONS);
        okio.Socket socket = response.socket();
        if (socket != null) b.socket(new CappedSocket(socket, maxMessageBytes));
        return b.build();
    }

    private static final class CappedSocket implements okio.Socket {
        private final okio.Socket delegate;
        private final Source source;

        CappedSocket(okio.Socket delegate, long max) {
            this.delegate = delegate;
            this.source = new CappedFrames(delegate.getSource(), max);
        }

        @Override
        public Source getSource() {
            return source;
        }

        @Override
        public Sink getSink() {
            return delegate.getSink();
        }

        @Override
        public void cancel() {
            delegate.cancel();
        }
    }

    static final class CappedFrames extends ForwardingSource {
        private static final int FIRST = 0, SECOND = 1, LENGTH = 2, MASK = 3, PAYLOAD = 4;

        private final long max;
        private int state = FIRST;
        private boolean fin;
        private boolean control;
        private boolean masked;
        private int lengthLeft;
        private int maskLeft;
        private long length;
        private long payloadLeft;
        private long messageBytes;

        CappedFrames(Source delegate, long max) {
            super(delegate);
            this.max = max;
        }

        @Override
        public long read(Buffer sink, long byteCount) throws IOException {
            Buffer got = new Buffer();
            long n = super.read(got, byteCount);
            if (n <= 0) return n;
            scan(got, n);
            sink.write(got, n);
            return n;
        }

        private void scan(Buffer b, long n) throws IOException {
            long i = 0;
            while (i < n) {
                if (state == PAYLOAD) {
                    long skip = Math.min(payloadLeft, n - i);
                    i += skip;
                    payloadLeft -= skip;
                    if (payloadLeft == 0) state = FIRST;
                    continue;
                }
                int v = b.getByte(i++) & 0xff;
                switch (state) {
                    case FIRST:
                        fin = (v & 0x80) != 0;
                        control = (v & 0x08) != 0;
                        state = SECOND;
                        break;
                    case SECOND:
                        masked = (v & 0x80) != 0;
                        int len7 = v & 0x7f;
                        length = len7 < 126 ? len7 : 0;
                        lengthLeft = len7 == 126 ? 2 : len7 == 127 ? 8 : 0;
                        state = lengthLeft > 0 ? LENGTH : MASK;
                        if (state == MASK) headerLengthDone();
                        break;
                    case LENGTH:
                        length = (length << 8) | v;
                        if (--lengthLeft == 0) {
                            if (length < 0) throw new ProtocolException("event frame length out of range");
                            state = MASK;
                            headerLengthDone();
                        }
                        break;
                    case MASK:
                        if (--maskLeft == 0) startPayload();
                        break;
                    default:
                        throw new IllegalStateException();
                }
            }
        }

        private void headerLengthDone() throws ProtocolException {
            if (!control) {
                messageBytes += length;
                if (messageBytes > max) {
                    throw new OversizedMessage(max);
                }
                if (fin) messageBytes = 0;
            }
            maskLeft = masked ? 4 : 0;
            if (maskLeft == 0) startPayload();
        }

        private void startPayload() {
            payloadLeft = length;
            state = payloadLeft > 0 ? PAYLOAD : FIRST;
        }
    }
}
