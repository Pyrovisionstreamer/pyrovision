package android.os;

import java.util.function.BiConsumer;

/** In place of android.jar's, whose static methods a test can't watch. */
public final class Trace {
    public static BiConsumer<String, Long> onCounter;

    public static void setCounter(String name, long value) {
        if (onCounter != null) onCounter.accept(name, value);
    }
}
