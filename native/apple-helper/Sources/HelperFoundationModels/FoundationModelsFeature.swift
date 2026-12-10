import Foundation
import HelperKit

#if canImport(FoundationModels)
import FoundationModels
#endif

/// Apple's on-device language model (macOS 26 and later).
///
/// This module only reports whether the model can be used. Each app adds its
/// own commands, prompts, and `@Generable` types on top, with
/// [`FoundationModelsFeature.availability()`] guarding them.
public struct FoundationModelsFeature: HelperFeature {
    public let name = "foundationModels"
    public let commands: [String: CommandHandler]

    /// `commands` are the app's own language-model commands; they run only
    /// after the model is available.
    public init(commands: [String: CommandHandler] = [:]) {
        self.commands = commands.mapValues { handler in
            { request in
                let capability = Self.availability()
                guard capability.state == .ready else { throw HelperError.unavailable(capability) }
                return try await handler(request)
            }
        }
    }

    public func probe() async -> Capability {
        Self.availability()
    }

    /// Maps `SystemLanguageModel.default.availability` and the user's
    /// language to a capability. Cheap: it loads no model.
    public static func availability() -> Capability {
        #if canImport(FoundationModels)
        guard #available(macOS 26, *) else {
            return .unsupported("osTooOld", "Needs macOS 26 or later.")
        }
        let model = SystemLanguageModel.default
        switch model.availability {
        case .available:
            guard model.supportsLocale(Locale.current) else {
                return .unsupported(
                    "languageNotSupported",
                    "Apple Intelligence doesn't support this Mac's language.")
            }
            var details: [String: String] = [:]
            if #available(macOS 26.4, *) {
                details["contextSize"] = String(model.contextSize)
            }
            return Capability(state: .ready, details: details.isEmpty ? nil : details)
        case .unavailable(.deviceNotEligible):
            return .unsupported("deviceNotEligible", "This Mac can't run Apple Intelligence.")
        case .unavailable(.appleIntelligenceNotEnabled):
            return .setup(
                "appleIntelligenceNotEnabled",
                "Turn on Apple Intelligence in System Settings › Apple Intelligence & Siri.")
        case .unavailable(.modelNotReady):
            return .setup(
                "modelNotReady",
                "macOS is still downloading or preparing the Apple Intelligence model.")
        case .unavailable(let other):
            return .failed("Apple Intelligence is unavailable: \(other).")
        }
        #else
        return .unsupported("notInSdk", "Built without the Foundation Models framework.")
        #endif
    }
}
