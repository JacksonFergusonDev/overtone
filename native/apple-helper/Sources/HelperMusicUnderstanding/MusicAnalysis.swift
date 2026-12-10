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
    public var activity: [TimedValue]
}

public struct LoudnessAnalysis: Codable, Sendable, Equatable {
    /// Integrated loudness in LUFS (ITU-R BS.1770); absent for silence.
    public var integrated: Double?
    /// Peak level as the framework reports it.
    public var peak: Double
}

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
    /// Seconds per point of the instrument activity curves, each point the
    /// highest value in its window. The framework gives 20 points a second;
    /// the default is 0.5 s, and 0 keeps every point.
    public var activityInterval: Double?

    public init(path: String, analyses: [String]? = nil, activityInterval: Double? = nil) {
        self.path = path
        self.analyses = analyses
        self.activityInterval = activityInterval
    }

    public static let defaultActivityInterval = 0.5
}

/// Keeps the highest value in each `interval`-second window, at the window's
/// first point's time.
func maxPool(_ points: [TimedValue], interval: Double) -> [TimedValue] {
    guard interval > 0, var current = points.first else { return points }
    var pooled: [TimedValue] = []
    for point in points.dropFirst() {
        if point.time - current.time < interval {
            current.value = max(current.value, point.value)
        } else {
            pooled.append(current)
            current = point
        }
    }
    pooled.append(current)
    return pooled
}

/// Pitch class of each tonic spelling the framework uses.
let tonicPitchClasses: [String: (Int, String)] = [
    "c": (0, "C"), "cSharp": (1, "C#"), "dFlat": (1, "Db"), "d": (2, "D"),
    "dSharp": (3, "D#"), "eFlat": (3, "Eb"), "e": (4, "E"), "f": (5, "F"),
    "fSharp": (6, "F#"), "gFlat": (6, "Gb"), "g": (7, "G"), "gSharp": (8, "G#"),
    "aFlat": (8, "Ab"), "a": (9, "A"), "aSharp": (10, "A#"), "bFlat": (10, "Bb"),
    "b": (11, "B"),
]
