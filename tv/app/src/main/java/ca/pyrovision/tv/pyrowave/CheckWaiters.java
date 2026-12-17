package ca.pyrovision.tv.pyrowave;

import java.util.ArrayList;
import java.util.Collections;
import java.util.List;

final class CheckWaiters<C> {
    private int run;
    private boolean live;
    private final List<C> waiters = new ArrayList<>();

    synchronized int start(C first) {
        run++;
        live = true;
        waiters.clear();
        if (first != null) waiters.add(first);
        return run;
    }

    synchronized boolean attach(C c) {
        if (!live) return false;
        if (c != null) waiters.add(c);
        return true;
    }

    synchronized boolean live() {
        return live;
    }

    synchronized boolean current(int id) {
        return id == run;
    }

    synchronized List<C> end(int id) {
        if (id != run || !live) return Collections.emptyList();
        live = false;
        List<C> out = new ArrayList<>(waiters);
        waiters.clear();
        return out;
    }
}
