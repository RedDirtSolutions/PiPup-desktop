// swift-tools-version: 6.0
import PackageDescription

let package = Package(
    name: "PiPupDesktopKit",
    platforms: [.macOS(.v15)],
    products: [.library(name: "PiPupDesktopKit", targets: ["PiPupDesktopKit"]), .library(name: "RTSPReader", targets: ["RTSPReader"])],
    targets: [
        .target(name: "PiPupDesktopKit"),
        // built by ../rtsp/build.sh
        .binaryTarget(name: "RTSPReader", path: "Frameworks/RTSPReader.xcframework"),
        .testTarget(name: "PiPupDesktopKitTests", dependencies: ["PiPupDesktopKit"]),
    ]
)
