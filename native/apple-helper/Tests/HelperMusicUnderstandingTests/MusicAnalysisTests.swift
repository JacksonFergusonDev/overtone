import Foundation
import Testing

@testable import HelperMusicUnderstanding

@Test func maxPoolKeepsTheHighestValueInEachWindow() {
    let points = (0..<10).map { TimedValue(time: Double($0) * 0.05, value: Double($0 % 4)) }
    let pooled = maxPool(points, interval: 0.2)
    #expect(pooled.map(\.time) == [0, 0.2, 0.4])
    #expect(pooled.map(\.value) == [3, 3, 1])
}

@Test func maxPoolWithZeroIntervalKeepsEveryPoint() {
    let points = [TimedValue(time: 0, value: 1), TimedValue(time: 0.05, value: 0)]
    #expect(maxPool(points, interval: 0) == points)
    #expect(maxPool([], interval: 0.5).isEmpty)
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
    #expect(params.activityInterval == nil)
}
