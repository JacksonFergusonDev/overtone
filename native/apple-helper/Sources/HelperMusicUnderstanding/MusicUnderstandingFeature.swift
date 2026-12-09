import Foundation
import HelperKit

#if canImport(MusicUnderstanding)
import AVFoundation
import CoreMedia
import MusicUnderstanding
#endif

/// Apple's Music Understanding framework (macOS 27 and later): beats, bars,
/// tempo, keys, sections, instrument activity, loudness, and pace.
///
/// Commands:
/// - `musicUnderstanding.analyze` with [`AnalyzeParams`], answering a
///   [`MusicAnalysis`].
public struct MusicUnderstandingFeature: HelperFeature {
    public let name = "musicUnderstanding"

    public init() {}

    public var commands: [String: CommandHandler] {
        [
            "musicUnderstanding.analyze": { request in
                let params: AnalyzeParams = try request.params()
                return AnyEncodable(try await Self.analyze(params))
            },
        ]
    }

    /// The framework has no availability API, so the probe analyzes the
    /// rhythm of a short generated click track.
    public func probe() async -> Capability {
        #if canImport(MusicUnderstanding)
        guard #available(macOS 27, *) else {
            return .unsupported("osTooOld", "Needs macOS 27 or later.")
        }
        do {
            let clip = try ClickTrack.write()
            defer { try? FileManager.default.removeItem(at: clip.deletingLastPathComponent()) }
            let result = try await Self.analyze(
                AnalyzeParams(path: clip.path, analyses: ["rhythm"]))
            guard let rhythm = result.rhythm, !rhythm.beats.isEmpty else {
                return .failed("Music Understanding found no beats in its test clip.")
            }
            return .ready
        } catch {
            return .failed("Music Understanding failed its test: \(HelperError.failed(error).message)")
        }
        #else
        return .unsupported("notInSdk", "Built without the Music Understanding framework.")
        #endif
    }

    static func analyze(_ params: AnalyzeParams) async throws -> MusicAnalysis {
        #if canImport(MusicUnderstanding)
        guard #available(macOS 27, *) else {
            throw HelperError.unavailable(.unsupported("osTooOld", "Needs macOS 27 or later."))
        }
        return try await Analyzer.analyze(params)
        #else
        throw HelperError.unavailable(.unsupported("notInSdk"))
        #endif
    }
}

#if canImport(MusicUnderstanding)
@available(macOS 27, *)
enum Analyzer {
    static let types: [String: AnalysisType] = [
        "rhythm": .rhythm, "key": .key, "structure": .structure,
        "instrumentActivity": .instrumentActivity, "loudness": .loudness, "pace": .pace,
    ]

    static func analyze(_ params: AnalyzeParams) async throws -> MusicAnalysis {
        let url = URL(fileURLWithPath: params.path)
        guard FileManager.default.isReadableFile(atPath: url.path) else {
            throw HelperError(code: "notFound", message: "can't read \(params.path)")
        }
        var requested = Set<AnalysisType>()
        for name in params.analyses ?? Array(types.keys) {
            guard let type = types[name] else {
                throw HelperError.invalidParams("unknown analysis \(name)")
            }
            requested.insert(type)
        }
        // Precise timing, or compressed formats such as MP3 can come back with
        // times that drift from a sample-accurate decode.
        let asset = AVURLAsset(url: url, options: [AVURLAssetPreferPreciseDurationAndTimingKey: true])
        let session: MusicUnderstandingSession
        let result: MusicUnderstandingSession.SessionResult
        do {
            session = try await MusicUnderstandingSession(asset: asset)
            result = try await session.analyze(for: requested)
        } catch let error as MusicUnderstandingError {
            throw HelperError(code: code(error), message: "\(error)")
        }
        let duration = try? await asset.load(.duration).seconds
        let interval = params.curveInterval ?? AnalyzeParams.defaultCurveInterval
        return MusicAnalysis(
            osBuild: operatingSystemBuild(),
            duration: duration.flatMap(finite),
            rhythm: result.rhythm.map(rhythm),
            keys: result.key.map(keys),
            structure: result.structure.map(structure),
            instruments: result.instrumentActivity.map { instruments($0, interval: interval) },
            loudness: result.loudness.map { loudness($0, interval: interval) },
            pace: result.pace.map { $0.ranges.map { span($0.range, $0.value) } }
        )
    }

    static func code(_ error: MusicUnderstandingError) -> String {
        switch error {
        case .invalidAsset: "invalidAsset"
        case .hasProtectedContent: "protectedContent"
        case .sessionInProgress: "sessionInProgress"
        case .emptyAnalysisSet: "invalidParams"
        case .internalError: "internalError"
        @unknown default: "failed"
        }
    }

    static func seconds(_ time: CMTime) -> Double {
        finite(time.seconds) ?? 0
    }

    static func finite(_ value: Double) -> Double? {
        value.isFinite ? value : nil
    }

    static func span(_ range: CMTimeRange) -> TimeSpan {
        TimeSpan(start: seconds(range.start), end: seconds(range.end))
    }

    static func span(_ range: CMTimeRange, _ value: Double) -> SpanValue {
        SpanValue(start: seconds(range.start), end: seconds(range.end), value: finite(value) ?? 0)
    }

    static func rhythm(_ r: RhythmResult) -> RhythmAnalysis {
        RhythmAnalysis(
            beats: r.beats.map(seconds),
            bars: r.bars.map(seconds),
            bpm: r.beatsPerMinute.flatMap { finite(Double($0)) }
        )
    }

    static func keys(_ r: KeyResult) -> [KeySpan] {
        r.ranges.compactMap { ranged in
            guard let (pitchClass, tonic) = tonicPitchClasses[ranged.value.tonic.rawValue] else {
                return nil
            }
            return KeySpan(
                start: seconds(ranged.range.start), end: seconds(ranged.range.end),
                pitchClass: pitchClass, tonic: tonic, minor: ranged.value.mode == .minor)
        }
    }

    static func structure(_ r: StructureResult) -> StructureAnalysis {
        StructureAnalysis(
            sections: r.sections.map(span), segments: r.segments.map(span),
            phrases: r.phrases.map(span))
    }

    static func instruments(
        _ r: InstrumentActivityResult, interval: Double
    ) -> [String: InstrumentActivity] {
        var all: [String: InstrumentActivity] = [:]
        let names = Set(r.ranges.keys).union(r.activity.keys)
        for instrument in names {
            all[instrument.rawValue] = InstrumentActivity(
                spans: (r.ranges[instrument] ?? []).map(span),
                activity: curve(
                    (r.activity[instrument] ?? []).map {
                        TimedValue(time: seconds($0.time), value: finite(Double($0.value)) ?? 0)
                    }, interval: interval))
        }
        return all
    }

    static func loudness(_ r: LoudnessResult, interval: Double) -> LoudnessAnalysis {
        let shortTerm = r.shortTerm.map {
            TimedValue(time: seconds($0.time), value: max(silentLoudness, finite(Double($0.value)) ?? silentLoudness))
        }
        return LoudnessAnalysis(
            integrated: finite(Double(r.integrated.value)),
            peak: finite(Double(r.peak.value)) ?? 0,
            shortTerm: shortTerm.isEmpty ? nil : curve(shortTerm, interval: interval))
    }
}

/// A short click track at 120 BPM for the capability probe.
enum ClickTrack {
    static func write() throws -> URL {
        let dir = FileManager.default.temporaryDirectory
            .appendingPathComponent("apple-helper-probe-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        let url = dir.appendingPathComponent("click.wav")
        let rate = 44_100.0
        let seconds = 8.0
        guard let format = AVAudioFormat(standardFormatWithSampleRate: rate, channels: 1),
            let buffer = AVAudioPCMBuffer(
                pcmFormat: format, frameCapacity: AVAudioFrameCount(rate * seconds)),
            let samples = buffer.floatChannelData?[0]
        else {
            throw HelperError(code: "failed", message: "couldn't make the test clip")
        }
        buffer.frameLength = buffer.frameCapacity
        for i in 0..<Int(buffer.frameLength) {
            let t = Double(i) / rate
            let sinceBeat = t.truncatingRemainder(dividingBy: 0.5)
            let envelope = exp(-sinceBeat * 40)
            let pitch = Int(t / 0.5) % 4 == 0 ? 1_200.0 : 800.0
            samples[i] = Float(0.8 * envelope * sin(2 * .pi * pitch * t))
        }
        let file = try AVAudioFile(forWriting: url, settings: format.settings)
        try file.write(from: buffer)
        return url
    }
}
#endif
