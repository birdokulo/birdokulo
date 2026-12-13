# SPDX-License-Identifier: MIT
# The plugin's platform code for iOS and macOS with CocoaPods (Swift Package Manager: birdokulo_sdk/Package.swift).
Pod::Spec.new do |s|
  s.name             = 'birdokulo_sdk'
  s.version          = '0.0.1'
  s.summary          = 'IOSurfaces for the birdokulo map, shown as a Flutter texture without a copy.'
  s.homepage         = 'https://github.com/birdokulo/birdokulo'
  s.license          = { :type => 'MIT', :file => '../LICENSE' }
  s.author           = { 'birdokulo' => 'https://github.com/birdokulo' }
  s.source           = { :path => '.' }
  s.source_files     = 'birdokulo_sdk/Sources/birdokulo_sdk/**/*.swift'
  s.ios.dependency 'Flutter'
  s.osx.dependency 'FlutterMacOS'
  s.ios.deployment_target = '15.0'
  s.osx.deployment_target = '12.0'
  s.frameworks       = 'CoreVideo', 'IOSurface'
  s.pod_target_xcconfig = { 'DEFINES_MODULE' => 'YES' }
  s.swift_version    = '5.0'
end
