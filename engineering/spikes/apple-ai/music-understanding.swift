import Foundation
import AVFoundation
import MusicUnderstanding
import CoreMedia

func secs(_ t: CMTime) -> Double { t.seconds }
let enc = JSONEncoder()
@main struct Main {
  static func main() async {
    let paths = CommandLine.arguments.dropFirst()
    for p in paths {
      let url = URL(fileURLWithPath: p)
      let t0 = Date()
      do {
        let asset = AVURLAsset(url: url)
        let session = try await MusicUnderstandingSession(asset: asset)
        let r = try await session.analyze()
        let dt = Date().timeIntervalSince(t0)
        let dur = try await asset.load(.duration).seconds
        var o: [String: Any] = ["path": p, "secs": dt, "dur": dur]
        o["bpm"] = r.rhythm?.beatsPerMinute
        o["beats"] = r.rhythm?.beats.count
        o["bars"] = r.rhythm?.bars.count
        o["firstBeat"] = r.rhythm?.beats.first.map(secs)
        if let k = r.key { o["keys"] = k.ranges.map { "\($0.value.tonic.rawValue)\($0.value.mode == .minor ? "m" : "") @\(Int($0.range.start.seconds))-\(Int($0.range.end.seconds))" } }
        if let s = r.structure { o["sections"] = s.sections.map { [Int($0.start.seconds), Int($0.end.seconds)] }; o["phrases"] = s.phrases.count; o["segments"] = s.segments.count }
        if let l = r.loudness { o["lufs"] = l.integrated.value; o["peak"] = l.peak.value }
        if let pc = r.pace { o["pace"] = pc.ranges.prefix(6).map { [Int($0.range.start.seconds), $0.value] } }
        if let ia = r.instrumentActivity { var m: [String: Any] = [:]; for (k, v) in ia.ranges { m[k.rawValue] = v.map { [Int($0.start.seconds), Int($0.end.seconds)] } }; o["inst"] = m }
        let d = try JSONSerialization.data(withJSONObject: o, options: [.sortedKeys])
        print(String(data: d, encoding: .utf8)!)
      } catch {
        print("{\"path\":\"\(p)\",\"error\":\"\(error)\"}")
      }
      fflush(stdout)
    }
  }
}
