package ca.pyrovision.tv.link;

import ca.pyrovision.tv.link.LinkModels.Status;

public enum EngineState {
    UNKNOWN,
    RUNNING,
    RESTARTING,
    STOPPED,
    UNREACHABLE;

    public static EngineState of(Status s) {
        if (s == null) return UNKNOWN;
        if (s.engineRunning) return RUNNING;
        if (Status.ENGINE_RESTARTING.equals(s.engineState)) return RESTARTING;
        if (Status.ENGINE_STOPPED.equals(s.engineState)) return STOPPED;
        return UNREACHABLE;
    }

    public boolean down() {
        return this == STOPPED || this == UNREACHABLE;
    }
}
