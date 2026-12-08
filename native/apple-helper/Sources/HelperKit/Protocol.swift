import Foundation

/// The wire protocol version. Bump it when a request or response changes
/// shape incompatibly; hosts refuse a helper whose version they don't know.
public let helperProtocolVersion = 1

/// The fields every request line carries.
///
/// A request is one line of JSON on stdin:
/// `{"id": 1, "command": "musicUnderstanding.analyze", "params": {...}}`.
/// Each response is one line on stdout with the same `id` and either
/// `result` or `error`.
struct RequestHead: Decodable {
    let id: Int
    let command: String
}

private struct ParamsEnvelope<P: Decodable>: Decodable {
    let params: P
}

/// A request's raw line, from which a command decodes its own parameters.
public struct Request: Sendable {
    public let id: Int
    public let command: String
    let line: Data

    /// Decodes the request's `params` object as `P`.
    public func params<P: Decodable>(_ type: P.Type = P.self) throws -> P {
        do {
            return try JSONDecoder().decode(ParamsEnvelope<P>.self, from: line).params
        } catch {
            throw HelperError.invalidParams("\(error)")
        }
    }
}

/// An error a command reports to the host. `code` is stable for programs;
/// `message` is for people.
public struct HelperError: Error, Encodable, Sendable, Equatable {
    public let code: String
    public let message: String

    public init(code: String, message: String) {
        self.code = code
        self.message = message
    }

    public static func invalidParams(_ message: String) -> HelperError {
        HelperError(code: "invalidParams", message: message)
    }

    public static func unknownCommand(_ command: String) -> HelperError {
        HelperError(code: "unknownCommand", message: "no command named \(command)")
    }

    /// The command exists but its feature isn't usable here.
    public static func unavailable(_ capability: Capability) -> HelperError {
        HelperError(
            code: "unavailable",
            message: capability.message ?? capability.reason ?? capability.state.rawValue
        )
    }

    public static func failed(_ error: any Error) -> HelperError {
        if let helperError = error as? HelperError { return helperError }
        return HelperError(code: "failed", message: String(describing: error))
    }

    public static let timedOut = HelperError(code: "timedOut", message: "timed out")
}

struct SuccessResponse<R: Encodable>: Encodable {
    let id: Int
    let result: R
}

struct ErrorResponse: Encodable {
    let id: Int?
    let error: HelperError
}

/// Wraps any `Encodable` result so commands can return different types.
public struct AnyEncodable: Encodable, Sendable {
    private let encodeTo: @Sendable (any Encoder) throws -> Void

    public init<T: Encodable & Sendable>(_ value: T) {
        encodeTo = { try value.encode(to: $0) }
    }

    public func encode(to encoder: any Encoder) throws {
        try encodeTo(encoder)
    }
}

/// Runs `operation`, giving up after `seconds`.
public func withTimeout<T: Sendable>(
    seconds: Double,
    _ operation: @escaping @Sendable () async throws -> T
) async throws -> T {
    try await withThrowingTaskGroup(of: T.self) { group in
        group.addTask { try await operation() }
        group.addTask {
            try await Task.sleep(nanoseconds: UInt64(seconds * 1_000_000_000))
            throw HelperError.timedOut
        }
        defer { group.cancelAll() }
        guard let first = try await group.next() else { throw HelperError.timedOut }
        return first
    }
}
