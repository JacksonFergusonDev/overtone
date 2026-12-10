import Foundation
import AVFoundation
import MusicUnderstanding
@main struct Main { static func main() async throws {
  let out = URL(fileURLWithPath: CommandLine.arguments[1])
  for (i, p) in CommandLine.arguments.dropFirst(2).enumerated() {
    let asset = AVURLAsset(url: URL(fileURLWithPath: p), options: [AVURLAssetPreferPreciseDurationAndTimingKey: true])
    let t = Date()
    let r = try await MusicUnderstandingSession(asset: asset).analyze()
    let secs = Date().timeIntervalSince(t)
    let dur = try await asset.load(.duration).seconds
    let enc = JSONEncoder(); enc.nonConformingFloatEncodingStrategy = .convertToString(positiveInfinity: "inf", negativeInfinity: "-inf", nan: "nan")
    let data = try enc.encode(r)
    var obj = try JSONSerialization.jsonObject(with: data) as! [String: Any]
    obj["_path"] = p; obj["_secs"] = secs; obj["_dur"] = dur
    try JSONSerialization.data(withJSONObject: obj).write(to: out.appendingPathComponent("\(i).json"))
    print(i, String(format: "%.1fs", secs), p)
  }
}}
