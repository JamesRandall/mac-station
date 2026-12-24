// swift-tools-version: 6.2
import PackageDescription

// The core is Rust: scripts/build-core.sh makes build/lib/libstation.a first
// (scripts/build-app.sh does everything).
let package = Package(
    name: "MacStation",
    platforms: [.macOS(.v26)],
    products: [
        .executable(name: "macstation-mcp", targets: ["macstation-mcp"]),
        .executable(name: "MacStation", targets: ["MacStation"]),
    ],
    dependencies: [
        .package(url: "https://github.com/sparkle-project/Sparkle", from: "2.6.0"),
    ],
    targets: [
        .systemLibrary(name: "CStation", path: "ffi/include"),
        .target(name: "StationKit", dependencies: ["CStation"], path: "Apps/StationKit",
                linkerSettings: [.unsafeFlags(["-L\(Context.packageDirectory)/build/lib"])]),
        .target(name: "StationAgent", dependencies: ["StationKit"], path: "Tools/StationAgent"),
        .executableTarget(name: "macstation-mcp", dependencies: ["StationAgent"], path: "Tools/macstation-mcp"),
        .executableTarget(
            name: "MacStation",
            dependencies: ["StationKit", "StationAgent", .product(name: "Sparkle", package: "Sparkle")],
            path: "Apps/MacStation",
            exclude: ["Info.plist", "Resources"],
            // Sparkle.framework is embedded in Contents/Frameworks.
            linkerSettings: [.unsafeFlags(["-Xlinker", "-rpath", "-Xlinker", "@executable_path/../Frameworks"])]
        ),
        .testTarget(name: "StationAgentTests", dependencies: ["StationAgent"], path: "Tests/StationAgentTests"),
    ],
    swiftLanguageModes: [.v5]
)
