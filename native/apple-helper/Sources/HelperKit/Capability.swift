import Foundation

/// Whether one feature can be used on this Mac, and if not, why.
///
/// The host app decides what to show from the state alone:
/// - `unsupported`: this Mac or OS can never run it. The app hides the
///   feature and says nothing.
/// - `ready`: the feature works.
/// - `setup`: the Mac supports it but something the user can fix or wait
///   for is missing (Apple Intelligence off, a model still downloading).
///   The app hides the feature and explains in its settings.
/// - `failed`: the Mac supports it but trying it failed. The app hides the
///   feature and shows the error in its settings.
public enum CapabilityState: String, Codable, Sendable, CaseIterable {
    case unsupported
    case ready
    case setup
    case failed
}

/// One feature's capability, as the helper reports it.
public struct Capability: Codable, Sendable, Equatable {
    public var state: CapabilityState
    /// A stable machine-readable reason for `unsupported` and `setup`, such
    /// as `osTooOld`, `notInSdk`, `deviceNotEligible`, or `modelNotReady`.
    public var reason: String?
    /// A plain-language explanation for the host app's settings.
    public var message: String?
    /// Feature-specific facts worth showing or logging, such as the
    /// language model's context size.
    public var details: [String: String]?

    public init(
        state: CapabilityState,
        reason: String? = nil,
        message: String? = nil,
        details: [String: String]? = nil
    ) {
        self.state = state
        self.reason = reason
        self.message = message
        self.details = details
    }

    public static let ready = Capability(state: .ready)

    public static func unsupported(_ reason: String, _ message: String? = nil) -> Capability {
        Capability(state: .unsupported, reason: reason, message: message)
    }

    public static func setup(_ reason: String, _ message: String) -> Capability {
        Capability(state: .setup, reason: reason, message: message)
    }

    public static func failed(_ message: String) -> Capability {
        Capability(state: .failed, reason: nil, message: message)
    }
}

/// Everything the helper can do on this Mac.
public struct CapabilityReport: Codable, Sendable, Equatable {
    /// The wire protocol version, [`helperProtocolVersion`].
    public var `protocol`: Int
    /// The helper's own name and version, such as `overtone-apple 0.1.0`.
    public var helper: String
    /// The running macOS version, such as `27.2.1`.
    public var os: String
    /// The macOS build, such as `26B131`. Hosts cache a report until it
    /// changes.
    public var osBuild: String
    /// Each feature by its name, such as `musicUnderstanding`.
    public var features: [String: Capability]

    public init(
        protocol: Int, helper: String, os: String, osBuild: String,
        features: [String: Capability]
    ) {
        self.protocol = `protocol`
        self.helper = helper
        self.os = os
        self.osBuild = osBuild
        self.features = features
    }
}

/// The running OS version as `major.minor.patch`.
public func operatingSystemVersion() -> String {
    let v = ProcessInfo.processInfo.operatingSystemVersion
    return "\(v.majorVersion).\(v.minorVersion).\(v.patchVersion)"
}

/// The running OS build, such as `26B131`, from `kern.osversion`.
public func operatingSystemBuild() -> String {
    // `operatingSystemVersionString` reads "Version 27.2.1 (Build 26B131)".
    let text = ProcessInfo.processInfo.operatingSystemVersionString
    guard let range = text.range(of: "Build ") else { return "" }
    return String(text[range.upperBound...].prefix { $0 != ")" })
}
