import Foundation

/// A span of a track, in seconds from its start.
public struct TimeSpan: Codable, Sendable, Equatable {
    public var start: Double
    public var end: Double

    public init(start: Double, end: Double) {
        self.start = start
        self.end = end
    }
}

/// A value at a moment, in seconds.
public struct TimedValue: Codable, Sendable, Equatable {
    public var time: Double
    public var value: Double
}

/// Values at a fixed interval: `values[i]` is at `start + i * interval`
/// seconds.
public struct Curve: Codable, Sendable, Equatable {
    public var start: Double
    public var interval: Double
    public var values: [Double]
}

/// A value over a span.
public struct SpanValue: Codable, Sendable, Equatable {
    public var start: Double
    public var end: Double
    public var value: Double
}

public struct RhythmAnalysis: Codable, Sendable, Equatable {
    /// Beat times in seconds.
    public var beats: [Double]
    /// Bar start times (downbeats) in seconds.
    public var bars: [Double]
    /// The tempo the framework reports for the whole track. Fast genres such
    /// as drum and bass often come back at half tempo, with a half-time beat
    /// grid to match; hosts should offer half and double.
    public var bpm: Double?
}

/// A key over a span of the track.
public struct KeySpan: Codable, Sendable, Equatable {
    public var start: Double
    public var end: Double
    /// 0 for C through 11 for B.
    public var pitchClass: Int
    /// The tonic as the framework spells it, such as `F#` or `Gb`.
    public var tonic: String
    public var minor: Bool
}

public struct StructureAnalysis: Codable, Sendable, Equatable {
    /// The largest unlabeled parts of the track.
    public var sections: [TimeSpan]
    public var segments: [TimeSpan]
    public var phrases: [TimeSpan]
}

/// Where one instrument group plays.
public struct InstrumentActivity: Codable, Sendable, Equatable {
    /// Spans where the instrument is present.
    public var spans: [TimeSpan]
    /// How active it is over time, 0 to 1.
    public var activity: Curve
}

public struct LoudnessAnalysis: Codable, Sendable, Equatable {
    /// Integrated loudness in LUFS (ITU-R BS.1770); absent for silence.
    public var integrated: Double?
    /// Peak level as the framework reports it. It stops at about 0 dB and
    /// its time is the end of the track, so it can't detect clipping.
    public var peak: Double
    /// Short-term loudness (3 s window) in LUFS, with silence at
    /// `silentLoudness`.
    public var shortTerm: Curve?
}

/// The LUFS that stands for silence, where the framework reports -inf.
public let silentLoudness = -70.0

/// Everything Music Understanding found in one track, with times in seconds.
/// Fields are absent when they weren't requested or the framework found
/// nothing.
public struct MusicAnalysis: Codable, Sendable, Equatable {
    /// The framework version that produced this, so hosts can reanalyze
    /// after an OS update changes the models.
    public var osBuild: String
    public var duration: Double?
    public var rhythm: RhythmAnalysis?
    public var keys: [KeySpan]?
    public var structure: StructureAnalysis?
    /// By instrument group: `vocal`, `drum`, `bass`, `other`.
    public var instruments: [String: InstrumentActivity]?
    public var loudness: LoudnessAnalysis?
    /// Events per minute over spans of the track.
    public var pace: [SpanValue]?
}

/// Parameters of `musicUnderstanding.analyze`.
public struct AnalyzeParams: Codable, Sendable {
    /// The audio file to analyze.
    public var path: String
    /// Which analyses to run (`rhythm`, `key`, `structure`,
    /// `instrumentActivity`, `loudness`, `pace`). All when absent.
    public var analyses: [String]?
    /// Seconds per value of the activity and loudness curves, each value
    /// the highest in its window. The framework gives activity 20 times a
    /// second and loudness 10 times; the default is 0.5 s, and 0 keeps the
    /// framework's own interval.
    public var curveInterval: Double?

    public init(path: String, analyses: [String]? = nil, curveInterval: Double? = nil) {
        self.path = path
        self.analyses = analyses
        self.curveInterval = curveInterval
    }

    public static let defaultCurveInterval = 0.5
}

/// Resamples regularly spaced points to one value per `interval` seconds
/// from the first point, keeping the highest value in each window. With an
/// `interval` of 0 or less, or one finer than the points, it keeps the
/// points' own spacing. A window with no points repeats the one before.
func curve(_ points: [TimedValue], interval: Double) -> Curve {
    guard let first = points.first else { return Curve(start: 0, interval: max(interval, 0), values: []) }
    let native = points.count > 1 ? points[1].time - first.time : 0
    let step = max(interval, native)
    guard step > 0 else { return Curve(start: first.time, interval: 0, values: [first.value]) }
    var values: [Double?] = []
    for point in points {
        let index = Int(((point.time - first.time) / step + 1e-6).rounded(.down))
        if index >= values.count {
            values.append(contentsOf: repeatElement(nil, count: index - values.count + 1))
        }
        values[index] = max(values[index] ?? -.infinity, point.value)
    }
    var filled: [Double] = []
    filled.reserveCapacity(values.count)
    for value in values {
        filled.append(value ?? filled.last ?? first.value)
    }
    return Curve(start: first.time, interval: step, values: filled)
}

/// Pitch class of each tonic spelling the framework uses.
let tonicPitchClasses: [String: (Int, String)] = [
    "c": (0, "C"), "cSharp": (1, "C#"), "dFlat": (1, "Db"), "d": (2, "D"),
    "dSharp": (3, "D#"), "eFlat": (3, "Eb"), "e": (4, "E"), "f": (5, "F"),
    "fSharp": (6, "F#"), "gFlat": (6, "Gb"), "g": (7, "G"), "gSharp": (8, "G#"),
    "aFlat": (8, "Ab"), "a": (9, "A"), "aSharp": (10, "A#"), "bFlat": (10, "Bb"),
    "b": (11, "B"),
]
