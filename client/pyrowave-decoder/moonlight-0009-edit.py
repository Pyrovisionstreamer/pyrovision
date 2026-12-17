#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""The app-side edits of moonlight patch 0009, applied to a fork tree (called by
make-moonlight-patch.sh): a lost PyroWave device (vendored patches 0018/0019) makes Moonlight
recreate its decoder, at most 3 times a minute per session (pyrowaveresetlimiter.h, with 2 s
and 4 s backoff), and then ends the stream with an error; and the +pv.9 build string.

    moonlight-0009-edit.py TREE
"""
import os
import shutil
import sys

tree = sys.argv[1]
here = os.path.dirname(os.path.abspath(__file__))


def edit(rel, old, new):
    path = f"{tree}/{rel}"
    s = open(path, newline="").read()
    assert s.count(old) == 1, f"{rel}: anchor not found once: {old[:60]!r}"
    open(path, "w", newline="").write(s.replace(old, new))


hdr = "app/streaming/video/pyrowave/pyrowavedecoder.h"
dec = "app/streaming/video/pyrowave/pyrowavedecoder.cpp"
ff = "app/streaming/video/ffmpeg.cpp"
ffh = "app/streaming/video/ffmpeg.h"
sh = "app/streaming/session.h"
scpp = "app/streaming/session.cpp"

# The limiter, byte for byte from client/pyrowave-decoder (tested by the maintainers' check.sh).
shutil.copyfile(f"{here}/pyrowaveresetlimiter.h", f"{tree}/app/streaming/video/pyrowave/pyrowaveresetlimiter.h")

edit(sh, '#include "video/clientpacingwarning.h"\n',
     '#include "video/clientpacingwarning.h"\n#include "video/pyrowave/pyrowaveresetlimiter.h"\n')
edit(sh, """    static Session* get()
    {
        return s_ActiveSession;
    }
""", """    static Session* get()
    {
        return s_ActiveSession;
    }

    // PyroWave's GPU device was lost (decoder thread). Returns how many ms to wait before sending
    // SDL_RENDER_DEVICE_RESET, or -1 after too many losses in a minute: then the stream has been
    // ended with an error (as for a terminated connection) and no reset should be sent.
    int64_t pyroWaveDeviceLost();
""")
edit(sh, "    bool m_UnexpectedTermination;\n",
     "    bool m_UnexpectedTermination;\n    PyroWaveResetLimiter m_PyroWaveResetLimiter;\n")
edit(scpp, "void Session::clConnectionTerminated(int errorCode)\n",
     """int64_t Session::pyroWaveDeviceLost()
{
    const int64_t delayMs = m_PyroWaveResetLimiter.onDeviceLost(SDL_GetTicks64());
    if (delayMs < 0) {
        SDL_LogError(SDL_LOG_CATEGORY_APPLICATION,
                     "PyroWave's GPU device was lost %d times within a minute; ending the stream",
                     PyroWaveResetLimiter::kMaxResets + 1);
        m_UnexpectedTermination = true;
        emit displayLaunchError(tr("The graphics chip stopped responding to the video decoder several times in a row, so the stream was ended.") + "\\n\\n" +
                                tr("Try streaming again. If it keeps happening, update the graphics driver or lower the streaming resolution."));

        // Push a quit event to the main loop, as for a terminated connection
        SDL_Event event;
        event.type = SDL_QUIT;
        event.quit.timestamp = SDL_GetTicks();
        SDL_PushEvent(&event);
    }
    return delayMs;
}

void Session::clConnectionTerminated(int errorCode)
""")

edit(hdr, "    bool lastFramePartial() const { return m_LastFramePartial; }\n",
     "    bool lastFramePartial() const { return m_LastFramePartial; }\n\n"
     "    // Whether the decoder's Vulkan device is lost (vendored patches 0018/0019: a failed submit\n"
     "    // or a GPU wait past its 5 s bound). It never comes back: the decoder must be recreated.\n"
     "    bool deviceLost() const;\n")

edit(dec, '''    case PYROWAVE_ERROR_FAILED_EXTERNAL_HANDLE: return "failed external handle";
''', '''    case PYROWAVE_ERROR_FAILED_EXTERNAL_HANDLE: return "failed external handle";
    case PYROWAVE_ERROR_DEVICE_LOST: return "device lost";
''')

edit(dec, "bool PyroWaveDecoder::hasAsynchronousOutput() const\n",
     "bool PyroWaveDecoder::deviceLost() const\n"
     "{\n"
     "    return m_Impl && m_Impl->device != nullptr && pyrowave_device_is_lost(m_Impl->device);\n"
     "}\n\n"
     "bool PyroWaveDecoder::hasAsynchronousOutput() const\n")

edit(ffh, "    uint64_t m_PyroWaveLastErrorLogUs = 0;\n",
     "    uint64_t m_PyroWaveLastErrorLogUs = 0;\n"
     "    bool m_PyroWaveResetRequested = false;\n")

# A lost device: recreate the decoder through Moonlight's own reset path (the same event the
# FFmpeg path sends after 20 failed decodes), once per decoder, after the session's backoff; the
# new decoder gets a new device. After 3 losses in a minute the session ends the stream instead.
edit(ff, '''    if (!decoded) {
        av_frame_free(&frame);
        m_PyroWaveRejectedFrames++;
''', '''    if (!decoded) {
        av_frame_free(&frame);
        m_PyroWaveRejectedFrames++;

        if (m_PyroWave->deviceLost() && !m_PyroWaveResetRequested) {
            m_PyroWaveResetRequested = true;
            // Don't consume any additional data
            SDL_AtomicSet(&m_DecoderThreadShouldQuit, 1);

            Session* session = Session::get();
            const int64_t delayMs = session != nullptr ? session->pyroWaveDeviceLost() : 0;
            if (delayMs < 0) {
                // The session has ended the stream with an error
                return DR_OK;
            }
            SDL_LogError(SDL_LOG_CATEGORY_APPLICATION,
                         "PyroWave's GPU device is lost (%s); recreating the decoder in %d ms",
                         m_PyroWave->lastError().c_str(), int(delayMs));
            if (delayMs > 0) {
                SDL_Delay(Uint32(delayMs));
            }

            SDL_Event event;
            event.type = SDL_RENDER_DEVICE_RESET;
            SDL_PushEvent(&event);
            return DR_OK;
        }
''')

# The build string: this series is +pv.9.
edit("app/app.pro", "6.2.0-daily.196+pv.8", "6.2.0-daily.196+pv.9")
