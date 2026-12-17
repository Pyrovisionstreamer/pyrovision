#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""The app-side edits of moonlight patch 0008, applied to a fork tree (called by
make-moonlight-patch.sh): the start-up shader cache file, the self-test log line, the +pv.8
build string.

    moonlight-0008-edit.py TREE
"""
import sys

tree = sys.argv[1]


def edit(rel, old, new):
    path = f"{tree}/{rel}"
    s = open(path, newline="").read()
    assert s.count(old) == 1, f"{rel}: anchor not found once: {old[:60]!r}"
    open(path, "w", newline="").write(s.replace(old, new))


dec = "app/streaming/video/pyrowave/pyrowavedecoder.cpp"

edit(dec, "#include <SDL.h>\n",
     '#include <SDL.h>\n#include "path.h"\n\n#include <QDir>\n#include <QFile>\n#include <QFileInfo>\n#include <QSaveFile>\n')

# The cache file's path and the two helpers, after logPyroWaveDevice().
edit(dec, '''class DecodePhaseTimer {''',
     '''// The decoder's Vulkan pipeline cache (vendored patch 0017), one file per GPU and driver
// version in Moonlight's cache folder (portable: cache\\ next to the exe), so a stream's
// start doesn't compile the decoder's pipelines again. The library checks the file (size,
// hash, GPU, driver version, Vulkan's own header) and ignores one it can't use.
QString pipelineCachePath(pyrowave_device device)
{
    pyrowave_device_info info = {};
    pyrowave_device_get_info(device, &info);
    return Path::getCacheFileInfo(QString::asprintf("pyrowave-pipelines-%04x-%04x-%08x.bin",
                                                    info.vendor_id, info.device_id,
                                                    info.driver_version)).absoluteFilePath();
}

// Gives the device its cache: the file's, or an empty one. Returns the file's size when used.
qint64 loadPipelineCache(pyrowave_device device)
{
    const QString path = pipelineCachePath(device);
    QByteArray data;
    QFile file(path);
    // Far larger than any decoder cache: don't read an unrelated huge file.
    if (file.size() <= 64 * 1024 * 1024 && file.open(QIODevice::ReadOnly)) {
        data = file.readAll();
    }
    const char* reason = nullptr;
    if (pyrowave_device_load_pipeline_cache(device, data.isEmpty() ? nullptr : data.constData(),
                                            size_t(data.size()), &reason)) {
        SDL_LogInfo(SDL_LOG_CATEGORY_APPLICATION, "PyroWave pipeline cache: loaded %lld bytes from %s",
                    (long long)data.size(), qPrintable(QDir::toNativeSeparators(path)));
        return data.size();
    }
    SDL_LogInfo(SDL_LOG_CATEGORY_APPLICATION, "PyroWave pipeline cache: starting empty (%s: %s)",
                qPrintable(QDir::toNativeSeparators(path)), reason ? reason : "?");
    return 0;
}

// Writes the cache when it grew (a write replaces the file atomically).
void savePipelineCache(pyrowave_device device, qint64 loadedBytes)
{
    const size_t size = pyrowave_device_get_pipeline_cache(device, nullptr, 0);
    if (size == 0 || qint64(size) == loadedBytes) {
        return;
    }
    QByteArray data(qsizetype(size), Qt::Uninitialized);
    const size_t written = pyrowave_device_get_pipeline_cache(device, data.data(), size);
    if (written == 0) {
        return;
    }
    data.truncate(qsizetype(written));
    const QString path = pipelineCachePath(device);
    QDir().mkpath(QFileInfo(path).absolutePath());
    QSaveFile file(path);
    if (file.open(QIODevice::WriteOnly) && file.write(data) == data.size() && file.commit()) {
        SDL_LogInfo(SDL_LOG_CATEGORY_APPLICATION, "PyroWave pipeline cache: saved %lld bytes",
                    (long long)data.size());
    }
    else {
        SDL_LogWarn(SDL_LOG_CATEGORY_APPLICATION, "PyroWave pipeline cache: could not write %s",
                    qPrintable(QDir::toNativeSeparators(path)));
    }
}

class DecodePhaseTimer {''')

edit(dec, '''    PyroWaveFraming::Frame parsed;
    bool reportDiagnostics = false;
''', '''    PyroWaveFraming::Frame parsed;
    bool reportDiagnostics = false;
    // The pipeline cache file's size when it was loaded (0: none), and whether to save it
    qint64 pipelineCacheBytes = 0;
    bool savePipelineCacheOnExit = false;
''')

edit(dec, '''        if (device != nullptr) {
            pyrowave_device_destroy(device);
        }
    }''', '''        if (device != nullptr) {
            if (savePipelineCacheOnExit) {
                savePipelineCache(device, pipelineCacheBytes);
            }
            pyrowave_device_destroy(device);
        }
    }''')

# Load once the device exists (both branches), before frame contexts and the decoder.
edit(dec, '''#endif
    // With two frame contexts, a decode blocks this thread until the GPU has''',
     '''#endif
    impl->pipelineCacheBytes = loadPipelineCache(impl->device);

    // With two frame contexts, a decode blocks this thread until the GPU has''')

# The self-test's verdict after 0007's options line; the cache is saved from here on.
edit(dec, '''    m_Impl = std::move(impl);
    return true;
}''', '''    // The decoder's self-test of F2 and F3 (vendored patch 0015): a fix it turned off shows
    // as UNAVAILABLE in the line above.
    {
        pyrowave_pv_selftest selftest = {};
        pyrowave_decoder_get_pv_selftest(impl->decoder, &selftest);
        if (selftest.ran) {
            SDL_LogInfo(SDL_LOG_CATEGORY_APPLICATION,
                        "PyroWave decoder self-test: F2 %s, F3 %s, reference Y PSNR %.1f dB, %.1f ms",
                        selftest.f2, selftest.f3, selftest.reference_psnr_y, selftest.ms);
        }
    }
    impl->savePipelineCacheOnExit = true;

    m_Impl = std::move(impl);
    return true;
}''')

# The build string: this series is +pv.8.
edit("app/app.pro", "6.2.0-daily.196+pv.7", "6.2.0-daily.196+pv.8")
