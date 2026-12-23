import Foundation
import Testing

@testable import HelperKit

private struct EchoParams: Codable, Sendable { let text: String }

private struct Fake: HelperFeature {
    let name: String
    let capability: Capability
    var delay: Double = 0

    func probe() async -> Capability {
        if delay > 0 { try? await Task.sleep(nanoseconds: UInt64(delay * 1_000_000_000)) }
        return capability
    }

    var commands: [String: CommandHandler] {
        [
            "\(name).echo": { request in
                let params: EchoParams = try request.params()
                return AnyEncodable(params)
            },
            "\(name).fail": { _ in throw HelperError(code: "nope", message: "always fails") },
        ]
    }
}

private func object(_ data: Data) throws -> [String: Any] {
    try #require(try JSONSerialization.jsonObject(with: data) as? [String: Any])
}

@Test func capabilitiesReportEveryFeature() async throws {
    let helper = Helper(
        name: "test-helper", version: "1.2.3",
        features: [
            Fake(name: "a", capability: .ready),
            Fake(name: "b", capability: .setup("modelNotReady", "downloading")),
        ])
    let report = await helper.capabilities()
    #expect(report.protocol == helperProtocolVersion)
    #expect(report.helper == "test-helper 1.2.3")
    #expect(report.features["a"] == .ready)
    #expect(report.features["b"]?.state == .setup)
    #expect(report.features["b"]?.reason == "modelNotReady")
}

@Test func slowProbeBecomesFailed() async {
    var helper = Helper(
        name: "t", version: "0", features: [Fake(name: "slow", capability: .ready, delay: 5)])
    helper.probeTimeout = 0.1
    let report = await helper.capabilities()
    #expect(report.features["slow"]?.state == .failed)
}

/// Records what happened, for tests that must not wait on a stuck task.
private actor Log {
    private(set) var entries: [String] = []
    func add(_ entry: String) { entries.append(entry) }

    /// Whether `entry` turns up within 30 seconds.
    func sees(_ entry: String) async -> Bool {
        for _ in 0..<3_000 {
            if entries.contains(entry) { return true }
            try? await Task.sleep(nanoseconds: 10_000_000)
        }
        return false
    }
}

@Test func timeoutFiresWhenTheWorkIgnoresCancellation() async {
    let log = Log()
    // Not awaited, so a regression fails here instead of hanging the suite.
    Task {
        do {
            try await withTimeout(seconds: 0.1) {
                await withUnsafeContinuation { (_: UnsafeContinuation<Void, Never>) in }
            }
        } catch {
            await log.add((error as? HelperError)?.code ?? "other")
        }
    }
    #expect(await log.sees("timedOut"))
}

@Test func cancellingTheCallerCancelsTheWork() async {
    let log = Log()
    let caller = Task {
        do {
            try await withTimeout(seconds: 600) {
                await log.add("started")
                do {
                    try await Task.sleep(nanoseconds: 600_000_000_000)
                } catch {
                    await log.add("work cancelled")
                }
            }
        } catch is CancellationError {
            await log.add("caller cancelled")
        }
    }
    #expect(await log.sees("started"))
    caller.cancel()
    #expect(await log.sees("work cancelled"))
    #expect(await log.sees("caller cancelled"))
}

@Test func timeoutPassesOnTheResultAndErrors() async throws {
    #expect(try await withTimeout(seconds: 60) { 7 } == 7)
    await #expect(throws: HelperError(code: "nope", message: "no")) {
        try await withTimeout(seconds: 60) { throw HelperError(code: "nope", message: "no") }
    }
}

@Test func commandResultCarriesTheRequestId() async throws {
    let helper = Helper(name: "t", version: "0", features: [Fake(name: "a", capability: .ready)])
    let line = #"{"id": 7, "command": "a.echo", "params": {"text": "hi"}}"#
    let response = try object(await helper.respond(to: Data(line.utf8)))
    #expect(response["id"] as? Int == 7)
    #expect((response["result"] as? [String: Any])?["text"] as? String == "hi")
    #expect(response["error"] == nil)
}

@Test func errorsAreReportedWithACode() async throws {
    let helper = Helper(name: "t", version: "0", features: [Fake(name: "a", capability: .ready)])
    for (line, code) in [
        (#"{"id": 1, "command": "a.fail"}"#, "nope"),
        (#"{"id": 2, "command": "missing"}"#, "unknownCommand"),
        (#"{"id": 3, "command": "a.echo", "params": {"wrong": 1}}"#, "invalidParams"),
    ] {
        let response = try object(await helper.respond(to: Data(line.utf8)))
        let error = try #require(response["error"] as? [String: Any])
        #expect(error["code"] as? String == code)
    }
}

@Test func malformedLineGetsAnErrorWithoutAnId() async throws {
    let helper = Helper(name: "t", version: "0", features: [])
    let response = try object(await helper.respond(to: Data("not json".utf8)))
    #expect(response["id"] == nil || response["id"] is NSNull)
    #expect((response["error"] as? [String: Any])?["code"] as? String == "invalidParams")
}

@Test func capabilitiesCommandWorksInServeMode() async throws {
    let helper = Helper(name: "t", version: "0", features: [Fake(name: "a", capability: .ready)])
    let response = try object(
        await helper.respond(to: Data(#"{"id": 1, "command": "capabilities"}"#.utf8)))
    let result = try #require(response["result"] as? [String: Any])
    #expect(result["protocol"] as? Int == helperProtocolVersion)
}

@Test func osBuildIsParsed() {
    #expect(!operatingSystemBuild().isEmpty)
}
