import CryptoKit
import Foundation
import LocalAuthentication

@_cdecl("guest_sign")
public func guestSign(_ message: UnsafePointer<UInt8>, _ length: Int,
                      _ point: UnsafeMutablePointer<UInt8>, _ signature: UnsafeMutablePointer<UInt8>) -> Int32 {
    guard SecureEnclave.isAvailable else { return 0 }
    do {
        let context = LAContext()
        context.interactionNotAllowed = true
        let dir = try FileManager.default.url(for: .applicationSupportDirectory, in: .userDomainMask,
                                               appropriateFor: nil, create: true).appendingPathComponent("HanasandCLI")
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true,
                                                attributes: [.posixPermissions: 0o700])
        let file = dir.appendingPathComponent("guest-v1.se")
        typealias Key = SecureEnclave.P256.Signing.PrivateKey
        let key: Key
        if FileManager.default.fileExists(atPath: file.path) {
            key = try Key(dataRepresentation: Data(contentsOf: file), authenticationContext: context)
        } else {
            key = try Key()
            // Only the enclave-wrapped representation leaves the hardware.
            try key.dataRepresentation.write(to: file, options: .withoutOverwriting)
        }
        let sig = try key.signature(for: Data(bytes: message, count: length)).derRepresentation
        let pub = key.publicKey.x963Representation
        guard pub.count == 65, sig.count <= 72 else { return 0 }
        pub.copyBytes(to: point, count: pub.count)
        sig.copyBytes(to: signature, count: sig.count)
        return Int32(sig.count)
    } catch { return 0 }
}
