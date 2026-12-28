// Offline Ed25519 release signing on the maintainer's Mac. Only public bytes leave this process.
import Foundation
import CryptoKit
import Security
let service = "com.hanasand.cli.release.ed25519"
let query:[String:Any] = [kSecClass as String:kSecClassGenericPassword,
  kSecAttrService as String:service,kSecAttrAccount as String:"release"]
var value:CFTypeRef?
var lookup=query
lookup[kSecReturnData as String]=true
let status=SecItemCopyMatching(lookup as CFDictionary,&value)
let key:Curve25519.Signing.PrivateKey
let mode=CommandLine.arguments.dropFirst().first
if status == errSecItemNotFound && mode == "init" {
  key=Curve25519.Signing.PrivateKey()
  var entry=query
  entry[kSecValueData as String]=key.rawRepresentation
  entry[kSecAttrAccessible as String]=kSecAttrAccessibleWhenUnlockedThisDeviceOnly
  guard SecItemAdd(entry as CFDictionary,nil)==errSecSuccess else {fatalError("Cannot store release key")}
} else {
  guard status==errSecSuccess, let data=value as? Data else {fatalError("Release key unavailable")}
  key=try Curve25519.Signing.PrivateKey(rawRepresentation:data)
}
let pub=key.publicKey.rawRepresentation.base64EncodedString()
if mode=="init" { print(pub) }
else {
  guard mode=="sign", CommandLine.arguments.count==3, CommandLine.arguments[2]==pub else {fatalError("Unexpected signing key")}
  let data=FileHandle.standardInput.readDataToEndOfFile()
  print(try key.signature(for:data).base64EncodedString())
}
