import Foundation
import FoundationModels

@Generable struct CleanTags {
  @Guide(description: "Artist name(s), cleaned: proper capitalization, no trailing whitespace, featured artists moved out to featuring")
  var artist: String
  @Guide(description: "Track title without the artist name, without junk like 'Free Download' or '[OUT NOW]' or website names")
  var title: String
  @Guide(description: "Mix or version name such as 'Original Mix', 'Dub', 'VIP', 'Extended Mix', or empty if none")
  var mix: String
  @Guide(description: "Featured artists, empty if none")
  var featuring: String
  @Guide(description: "Remixer name, empty if none")
  var remixer: String
}

@main struct Main {
  static func main() async throws {
    let m = SystemLanguageModel.default
    print("availability:", m.availability)
    print("supportedLanguages count:", m.supportedLanguages.count)
    guard case .available = m.availability else { return }
    let inputs = [
      "NUFFSEDD - JUMP AROUND DUB ",
      "United In Grief - Donsurf ",
      "Sammy Virji ft. Flowdan - If U Need It (Extended Mix) [FREE DOWNLOAD]",
      "skrillex_&_four_tet-baby_again-(vip)-WEB-2023",
      "Interplanetary Criminal x Eliza Rose - B.O.T.A. (Baddest Of Them All) [Higher Ground Remix] | www.djsounds.com",
    ]
    let t0 = Date()
    let session = LanguageModelSession(instructions: "You clean up messy DJ music metadata. Never invent information that is not in the input.")
    print("prewarm/create", Date().timeIntervalSince(t0))
    for s in inputs {
      let t = Date()
      let r = try await LanguageModelSession(instructions: "You clean up messy DJ music metadata parsed from filenames and tags. Never invent information that is not in the input.").respond(to: "Raw: \(s)", generating: CleanTags.self)
      print(String(format: "%.2fs", Date().timeIntervalSince(t)), s, "=>", r.content)
    }
    _ = session
  }
}
