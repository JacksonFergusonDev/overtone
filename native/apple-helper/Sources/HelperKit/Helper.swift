import Foundation

/// A command handler: decodes its parameters from the request and returns
/// an encodable result, or throws a [`HelperError`].
public typealias CommandHandler = @Sendable (Request) async throws -> AnyEncodable

/// One framework-backed feature the helper offers.
public protocol HelperFeature: Sendable {
    /// The feature's name in capability reports, such as `musicUnderstanding`.
    var name: String { get }
    /// Checks whether the feature works here. Must not throw: every failure
    /// becomes a `failed` capability. May take seconds (a model load), so
    /// hosts cache the report.
    func probe() async -> Capability
    /// The commands the feature handles, by full name (`feature.command`).
    var commands: [String: CommandHandler] { get }
}

/// The helper program: parses arguments, probes features, and serves
/// requests.
///
/// ```text
/// <helper> capabilities   print one CapabilityReport as JSON and exit
/// <helper> serve          answer JSON-line requests on stdin until EOF
/// <helper> version        print the name and version
/// ```
///
/// `serve` also answers the `capabilities` command. Requests are handled one
/// at a time in order; hosts that want parallel work start more processes.
public struct Helper: Sendable {
    public let name: String
    public let version: String
    public let features: [any HelperFeature]
    /// How long one feature's probe may take before it counts as failed.
    public var probeTimeout: Double = 120

    public init(name: String, version: String, features: [any HelperFeature]) {
        self.name = name
        self.version = version
        self.features = features
    }

    /// Runs the helper with the process's arguments and returns the exit code.
    public func main(arguments: [String] = CommandLine.arguments) async -> Int32 {
        switch arguments.dropFirst().first {
        case "capabilities":
            write(line: encode(await capabilities()))
            return 0
        case "serve":
            await serve()
            return 0
        case "version", "--version":
            print("\(name) \(version) (protocol \(helperProtocolVersion))")
            return 0
        default:
            FileHandle.standardError.write(
                Data("usage: \(name) capabilities | serve | version\n".utf8))
            return 2
        }
    }

    /// Probes every feature at once.
    public func capabilities() async -> CapabilityReport {
        let timeout = probeTimeout
        let results = await withTaskGroup(of: (String, Capability).self) { group in
            for feature in features {
                group.addTask {
                    do {
                        return (feature.name, try await withTimeout(seconds: timeout) {
                            await feature.probe()
                        })
                    } catch {
                        return (feature.name, .failed("the check took longer than \(Int(timeout)) s"))
                    }
                }
            }
            var all: [String: Capability] = [:]
            for await (name, capability) in group { all[name] = capability }
            return all
        }
        return CapabilityReport(
            protocol: helperProtocolVersion,
            helper: "\(name) \(version)",
            os: operatingSystemVersion(),
            osBuild: operatingSystemBuild(),
            features: results
        )
    }

    /// Answers one request line and returns the response line.
    public func respond(to line: Data) async -> Data {
        let head: RequestHead
        do {
            head = try JSONDecoder().decode(RequestHead.self, from: line)
        } catch {
            return encode(ErrorResponse(id: nil, error: .invalidParams("not a request: \(error)")))
        }
        let request = Request(id: head.id, command: head.command, line: line)
        do {
            let result = try await handle(request)
            return encode(SuccessResponse(id: head.id, result: result))
        } catch {
            return encode(ErrorResponse(id: head.id, error: .failed(error)))
        }
    }

    private func handle(_ request: Request) async throws -> AnyEncodable {
        if request.command == "capabilities" {
            return AnyEncodable(await capabilities())
        }
        for feature in features {
            if let handler = feature.commands[request.command] {
                return try await handler(request)
            }
        }
        throw HelperError.unknownCommand(request.command)
    }

    private func serve() async {
        while let line = readLine(strippingNewline: true) {
            guard !line.trimmingCharacters(in: .whitespaces).isEmpty else { continue }
            write(line: await respond(to: Data(line.utf8)))
        }
    }

    private func encode<T: Encodable>(_ value: T) -> Data {
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.sortedKeys, .withoutEscapingSlashes]
        do {
            return try encoder.encode(value)
        } catch {
            // Only non-finite floats fail to encode; report it rather than
            // print nothing and leave the host waiting.
            let fallback = ErrorResponse(id: nil, error: .failed(error))
            return (try? encoder.encode(fallback)) ?? Data("{}".utf8)
        }
    }

    private func write(line: Data) {
        FileHandle.standardOutput.write(line + Data("\n".utf8))
    }
}
