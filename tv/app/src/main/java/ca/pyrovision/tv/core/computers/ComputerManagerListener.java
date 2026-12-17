package ca.pyrovision.tv.core.computers;

import ca.pyrovision.tv.core.nvstream.http.ComputerDetails;

public interface ComputerManagerListener {
    void notifyComputerUpdated(ComputerDetails details);
}
