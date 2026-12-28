import AppKit
import AVFoundation

signal(SIGPIPE, SIG_IGN)
let app = NSApplication.shared
if CommandLine.arguments.contains("--access-status") {
    let mic = AVCaptureDevice.authorizationStatus(for: .audio)
    print("micAuthorized=\(mic == .authorized) micUndetermined=\(mic == .notDetermined) screenAllowed=\(CGPreflightScreenCaptureAccess())")
    exit(0)
}
if let i = CommandLine.arguments.firstIndex(of: "--transcribe"), i+1 < CommandLine.arguments.count {
    let url = URL(fileURLWithPath: CommandLine.arguments[i+1])
    Task { @MainActor in
        do {
            let words = try await VoiceCapture.transcribeFile(url)
            FileHandle.standardOutput.write(try JSONSerialization.data(withJSONObject: words))
            exit(0)
        } catch {
            fputs("Transcription failed: \(error.localizedDescription)\n", stderr); exit(1)
        }
    }
    dispatchMain()
}
let test = CommandLine.arguments.contains("--render-test") || CommandLine.arguments.contains("--bench")
if test && (ProcessInfo.processInfo.environment["LOCAL_VOICE_DATA_DIR"] == nil ||
            ProcessInfo.processInfo.environment["XDG_RUNTIME_DIR"] == nil) {
    fputs("Run test.sh in an isolated test directory.\n", stderr)
    exit(2)
}
let delegate = MainActor.assumeIsolated { SketchApp() }
app.setActivationPolicy(test ? .prohibited : .regular)
app.delegate = delegate
app.run()
