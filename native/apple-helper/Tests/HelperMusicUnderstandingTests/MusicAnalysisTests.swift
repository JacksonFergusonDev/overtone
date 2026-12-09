import Foundation
import Testing

@testable import HelperMusicUnderstanding

@Test func curveKeepsTheHighestValueInEachWindow() {
    let points = (0..<10).map { TimedValue(time: 0.1 + Double($0) * 0.05, value: Double($0 % 4)) }
    let pooled = curve(points, interval: 0.2)
    #expect(pooled.start == 0.1)
    #expect(pooled.interval == 0.2)
    #expect(pooled.values == [3, 3, 1])
}

@Test func curveNeverGoesFinerThanThePoints() {
    let points = (0..<4).map { TimedValue(time: Double($0) * 0.05, value: Double($0)) }
    let kept = curve(points, interval: 0)
    #expect(kept.interval == 0.05)
    #expect(kept.values == [0, 1, 2, 3])
    #expect(curve(points, interval: 0.01).values == [0, 1, 2, 3])
    #expect(curve([], interval: 0.5).values.isEmpty)
}

@Test func curveRepeatsTheLastValueAcrossAGap() {
    let points = [0, 0.05, 0.2].map { TimedValue(time: $0, value: $0 * 10) }
    #expect(curve(points, interval: 0).values == [0, 0.5, 0.5, 0.5, 2])
}

@Test func everyTonicSpellingHasAPitchClass() {
    #expect(tonicPitchClasses.count == 17)
    #expect(tonicPitchClasses["fSharp"]! == (6, "F#"))
    #expect(Set(tonicPitchClasses.values.map(\.0)) == Set(0..<12))
}

@Test func paramsDecodeWithOnlyAPath() throws {
    let params = try JSONDecoder().decode(AnalyzeParams.self, from: Data(#"{"path": "/a.flac"}"#.utf8))
    #expect(params.path == "/a.flac")
    #expect(params.analyses == nil)
    #expect(params.curveInterval == nil)
}
