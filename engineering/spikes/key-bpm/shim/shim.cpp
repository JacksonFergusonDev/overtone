// C ABI shim over libkeyfinder, qm-dsp and aubio for the key/BPM spike.
#include <keyfinder/keyfinder.h>
#include <keyfinder/audiodata.h>
#include "dsp/keydetection/GetKeyMode.h"
#include "dsp/onsets/DetectionFunction.h"
#include "dsp/tempotracking/TempoTrackV2.h"
#include "maths/MathUtilities.h"
extern "C" {
#include <aubio/aubio.h>
}
#include <vector>
#include <algorithm>
#include <cstring>

// libkeyfinder key_t: 0 A major, 1 A minor, 2 Bb major, ... 23 Ab minor, 24 silence.
extern "C" int kf_key(const float* mono, size_t n, unsigned sr) {
    try {
        KeyFinder::AudioData a;
        a.setFrameRate(sr);
        a.setChannels(1);
        a.addToSampleCount((unsigned)n);
        for (size_t i = 0; i < n; i++) a.setSample((unsigned)i, mono[i]);
        KeyFinder::KeyFinder k;
        return (int)k.keyOfAudio(a);
    } catch (...) { return -1; }
}

// Mixxx AnalyzerQueenMaryKey: GetKeyMode with default config; the global key
// is the one covering the most frames. Returns 0 (none), 1..12 major from C,
// 13..24 minor from C.
extern "C" int qm_key(const float* mono, size_t n, unsigned sr) {
    GetKeyMode::Config cfg(sr, 440.0f);
    GetKeyMode km(cfg);
    int block = km.getBlockSize(), hop = km.getHopSize();
    std::vector<double> buf(block);
    int counts[25] = {0};
    for (size_t start = 0; start + block <= n; start += hop) {
        for (int i = 0; i < block; i++) buf[i] = mono[start + i];
        int k = km.process(buf.data());
        if (k >= 0 && k <= 24) counts[k]++;
    }
    int best = 0;
    for (int k = 1; k <= 24; k++) {
        if (counts[k] > 0 && (best == 0 || counts[k] > counts[best])) best = k;
    }
    return best;
}

// Mixxx AnalyzerQueenMaryBeats: complex spectral difference DF, TempoTrackV2.
extern "C" size_t qm_beats(const float* mono, size_t n, unsigned sr, double* out, size_t cap) {
    const double kStepSecs = 0.01161;
    int step = (int)(sr * kStepSecs);
    int win = MathUtilities::nextPowerOfTwo(sr / 50);
    DFConfig c;
    c.DFType = DF_COMPLEXSD; c.stepSize = step; c.frameLength = win; c.dbRise = 3;
    c.adaptiveWhitening = false; c.whiteningRelaxCoeff = -1; c.whiteningFloor = -1;
    DetectionFunction df(c);
    std::vector<double> frame(win), dfv;
    for (long start = -(long)win / 2; start + win <= (long)n; start += step) {
        for (int i = 0; i < win; i++) {
            long j = start + i;
            frame[i] = (j >= 0 && j < (long)n) ? mono[j] : 0.0;
        }
        dfv.push_back(df.processTimeDomain(frame.data()));
    }
    // Mixxx skips the first 2 DF values and trailing zeros.
    size_t nz = dfv.size();
    while (nz > 0 && dfv[nz - 1] <= 0.0) nz--;
    if (nz <= 2) return 0;
    std::vector<double> d(dfv.begin() + 2, dfv.begin() + nz);
    // TempoTrackV2 expects beatPeriod pre-sized to the DF length, as Mixxx does.
    std::vector<double> period(d.size(), 0.0), beats;
    std::vector<double> tempi;
    TempoTrackV2 tt(sr, step);
    tt.calculateBeatPeriod(d, period, tempi);
    tt.calculateBeats(d, period, beats);
    size_t m = std::min(cap, beats.size());
    for (size_t i = 0; i < m; i++) out[i] = (beats[i] * step + step / 2.0) / sr;
    return m;
}

// aubio "default" tempo tracker, window 1024, hop 512 (the aubio CLI defaults).
extern "C" size_t aubio_beats(const float* mono, size_t n, unsigned sr, double* out, size_t cap, double* bpm_out) {
    const uint_t win = 1024, hop = 512;
    aubio_tempo_t* t = new_aubio_tempo("default", win, hop, sr);
    if (!t) return 0;
    fvec_t* in = new_fvec(hop);
    fvec_t* o = new_fvec(1);
    size_t m = 0;
    for (size_t start = 0; start + hop <= n; start += hop) {
        std::memcpy(in->data, mono + start, hop * sizeof(float));
        aubio_tempo_do(t, in, o);
        if (o->data[0] != 0 && m < cap) out[m++] = aubio_tempo_get_last_s(t);
    }
    *bpm_out = aubio_tempo_get_bpm(t);
    del_fvec(in); del_fvec(o); del_aubio_tempo(t);
    return m;
}
