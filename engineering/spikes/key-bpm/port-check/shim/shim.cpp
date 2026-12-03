// Reference: Homebrew LibKeyFinder 2.2.8 (GPL-3.0-or-later), linked only in
// this throwaway verification harness.
#include <keyfinder/keyfinder.h>
#include <keyfinder/audiodata.h>
#include <keyfinder/workspace.h>
#include <vector>

static void fill(KeyFinder::AudioData& a, const float* mono, size_t n, unsigned sr) {
    a.setFrameRate(sr);
    a.setChannels(1);
    a.addToSampleCount((unsigned)n);
    for (size_t i = 0; i < n; i++) a.setSample((unsigned)i, mono[i]);
}

extern "C" int kf_key(const float* mono, size_t n, unsigned sr) {
    try {
        KeyFinder::AudioData a;
        fill(a, mono, n, sr);
        KeyFinder::KeyFinder k;
        return (int)k.keyOfAudio(a);
    } catch (...) { return -1; }
}

// Same as keyOfAudio, but also returns the 72-band collapsed chroma.
extern "C" int kf_chroma(const float* mono, size_t n, unsigned sr, double* out72) {
    try {
        KeyFinder::AudioData a;
        fill(a, mono, n, sr);
        KeyFinder::KeyFinder k;
        KeyFinder::Workspace w;
        k.progressiveChromagram(a, w);
        k.finalChromagram(w);
        std::vector<double> c = w.chromagram->collapseToOneHop();
        for (int i = 0; i < 72; i++) out72[i] = c[i];
        return (int)k.keyOfChromagram(w);
    } catch (...) { return -1; }
}
