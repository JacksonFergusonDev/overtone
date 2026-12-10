// swift-tools-version: 6.0
//
// The Apple framework helper: a small program Overtone runs as a child
// process to reach Swift-only system frameworks (Music Understanding,
// Foundation Models). See engineering/decisions/apple-on-device-ai.md.
//
// HelperKit, HelperFoundationModels, and HelperMusicUnderstanding know
// nothing about Overtone, so they can move to a shared package later. Only
// the overtone-apple executable is Overtone's.
//
// The deployment target is macOS 13 so the package builds and its tests run
// on older SDKs and runners. Each framework module compiles its code only
// when the SDK has the framework (`#if canImport`) and runs it only on an OS
// that has it (`#available`), and the frameworks are weak-linked, so the
// helper starts on any macOS 13 or later and reports what it can't do.

import PackageDescription

let package = Package(
    name: "AppleHelper",
    platforms: [.macOS("13.0")],
    products: [
        .library(name: "HelperKit", targets: ["HelperKit"]),
        .library(name: "HelperFoundationModels", targets: ["HelperFoundationModels"]),
        .library(name: "HelperMusicUnderstanding", targets: ["HelperMusicUnderstanding"]),
        .executable(name: "overtone-apple", targets: ["overtone-apple"]),
    ],
    targets: [
        .target(name: "HelperKit"),
        .target(name: "HelperFoundationModels", dependencies: ["HelperKit"]),
        .target(name: "HelperMusicUnderstanding", dependencies: ["HelperKit"]),
        .executableTarget(
            name: "overtone-apple",
            dependencies: ["HelperKit", "HelperFoundationModels", "HelperMusicUnderstanding"]
        ),
        .testTarget(name: "HelperKitTests", dependencies: ["HelperKit"]),
        .testTarget(
            name: "HelperMusicUnderstandingTests", dependencies: ["HelperMusicUnderstanding"]),
    ]
)
