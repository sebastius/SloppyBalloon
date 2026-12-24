// swift-tools-version:5.9
// The shared core of Sloppy Balloon for the Apple apps. Run tools/build-apple.sh first:
// it makes balloon_coreFFI.xcframework and Sources/BalloonCore/balloon_core.swift.
import PackageDescription

let package = Package(
    name: "BalloonCore",
    platforms: [.iOS(.v17), .macOS(.v14), .macCatalyst(.v17)],
    products: [
        .library(name: "BalloonCore", targets: ["BalloonCore"]),
    ],
    targets: [
        .binaryTarget(name: "balloon_coreFFI", path: "balloon_coreFFI.xcframework"),
        .target(
            name: "BalloonCore",
            dependencies: ["balloon_coreFFI"],
            linkerSettings: [
                // what the Rust libraries use: TLS certificates, proxies
                .linkedFramework("Security"),
                .linkedFramework("SystemConfiguration"),
                .linkedFramework("CoreFoundation"),
            ]
        ),
        .testTarget(name: "BalloonCoreTests", dependencies: ["BalloonCore"]),
    ]
)
