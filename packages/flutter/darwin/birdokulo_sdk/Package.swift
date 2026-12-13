// swift-tools-version: 5.9
// SPDX-License-Identifier: MIT
// The plugin's platform code for iOS and macOS (Swift Package Manager): IOSurfaces for the map, shown as a Flutter
// texture without a copy (docs/map.md, "Flutter without a copy").

import PackageDescription

let package = Package(
    name: "birdokulo_sdk",
    platforms: [
        .iOS("15.0"),
        .macOS("12.0"),
    ],
    products: [
        .library(name: "birdokulo-sdk", targets: ["birdokulo_sdk"])
    ],
    dependencies: [
        .package(name: "FlutterFramework", path: "../FlutterFramework")
    ],
    targets: [
        .target(
            name: "birdokulo_sdk",
            dependencies: [
                .product(name: "FlutterFramework", package: "FlutterFramework")
            ]
        )
    ]
)
