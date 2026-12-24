package ca.pyrovision.tv;

import ca.pyrovision.tv.link.LinkManager;

/** What Home says where the PC's monitors and programs would be. */
final class HomeNote {
    private HomeNote() {}

    /** The note's string, or 0 for none. */
    static int emptyNote(LinkManager.State state, boolean noSources, boolean sourcesKnown, boolean refused) {
        if (!noSources) return 0;
        switch (state) {
            // The link is up before the PC's list arrives
            case ONLINE: return sourcesKnown ? R.string.pyro_no_sources : 0;
            case CONNECTING: return R.string.pyro_home_connecting_note;
            case OFFLINE: return refused ? 0 : R.string.pyro_home_offline_note;
            default: return 0;
        }
    }
}
