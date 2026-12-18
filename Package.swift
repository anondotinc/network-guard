// swift-tools-version: 5.9
import PackageDescription

let package = Package(
    name: "AnonNetworkHelper",
    platforms: [.macOS(.v13)],
    products: [
        // Chrome runs the Rust host built by scripts/build-mac-helper.mjs.
        .executable(name: "AnonNetworkHelperSetup", targets: ["AnonNetworkHelperSetup"]),
    ],
    targets: [
        .target(name: "NetworkHelperCore"),
        .target(name: "NetworkHelperSetupCore", dependencies: ["NetworkHelperCore"]),
        .executableTarget(name: "AnonNetworkHelperSetup", dependencies: ["NetworkHelperSetupCore", "NetworkHelperCore"]),
        .testTarget(name: "NetworkHelperCoreTests", dependencies: ["NetworkHelperCore"]),
        .testTarget(name: "NetworkHelperSetupTests", dependencies: ["NetworkHelperSetupCore"]),
    ]
)
