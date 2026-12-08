import Foundation
import FoundationModels
@Generable enum Verdict { case pass, warning, suspect, inconclusive }
@Generable struct LibraryFilter {
  @Guide(description: "Lowest BPM the user asked for, if any") var bpmMin: Double?
  @Guide(description: "Highest BPM the user asked for, if any") var bpmMax: Double?
  @Guide(description: "Musical key the user named, written like 'A minor' or 'C major', if any") var key: String?
  @Guide(description: "Whether the user also wants harmonically compatible keys") var includeCompatibleKeys: Bool?
  @Guide(description: "Genre the user named, if any") var genre: String?
  @Guide(description: "Artist the user named, if any") var artist: String?
  @Guide(description: "Audio quality verdicts the user asked about, if any. Suspected fake lossless or transcodes are 'suspect'.") var quality: [Verdict]?
  @Guide(description: "true only if user says vocal, false only if user says instrumental") var vocals: Bool?
  @Guide(description: "true only if the user asks for tracks missing tags") var missingTags: Bool?
}
@main struct Main { static func main() async throws {
  let qs = ["drum and bass over 170 that's in a minor or compatible keys",
            "instrumental garage tunes between 130 and 135",
            "anything by sammy virji",
            "show me tracks that might be fake lossless",
            "house tracks with no key or bpm tag",
            "vocal stuff around 124"]
  for q in qs {
    let t = Date()
    let s = LanguageModelSession(instructions: "Convert a DJ's library search into a filter. Only fill fields the user actually mentioned; leave everything else nil.")
    let r = try await s.respond(to: q, generating: LibraryFilter.self)
    print(String(format: "%.2fs", Date().timeIntervalSince(t)), q, "=>", r.content)
  }
}}
