import AVFoundation
import ScreenCaptureKit

/// One explicitly selected display per silent, local MP4. The recording delegate,
/// not the stream's stop callback, knows when it is safe to move the file.
@MainActor
final class ScreenCapture: NSObject, SCStreamDelegate, SCRecordingOutputDelegate {
    var onError: (String) -> Void = { _ in }

    private struct Failure: LocalizedError {
        let errorDescription: String?
        init(_ message: String) { errorDescription = message }
    }

    private var session: UUID?
    private var stream: SCStream?
    private var output: SCRecordingOutput?
    private var destination: URL?
    private var opening: CheckedContinuation<Void, Error>?
    private var closing: [CheckedContinuation<Void, Error>] = []
    private var deadline: Task<Void, Never>?

    func start(display id: CGDirectDisplayID, url: URL, compact: Bool) async throws {
        guard session == nil else { throw Failure("A screen recording is already in progress.") }
        guard id != kCGNullDirectDisplay else { throw Failure("Choose a connected display.") }
        guard url.isFileURL, url.pathExtension.lowercased() == "mp4",
              !FileManager.default.fileExists(atPath: url.path) else {
            throw Failure("Choose a new local MP4 file for this recording.")
        }

        try Task.checkCancellation()
        let token = UUID()
        session = token
        destination = url
        try await withTaskCancellationHandler {
            try await withCheckedThrowingContinuation { continuation in
                opening = continuation
                limit(seconds: 30, message: "Recording didn’t start. Check Screen Recording access and try again.")
                Task {
                    do {
                        guard session == token else { return }
                        // Query eligible displays only after an explicit recording action.
                        let content = try await SCShareableContent.current
                        guard session == token, opening != nil else { return }
                        guard let display = content.displays.first(where: { $0.displayID == id }) else {
                            throw Failure("The selected display disconnected. Choose a display and try again.")
                        }
                        try await attach(display, url: url, compact: compact)
                    } catch {
                        if session == token { finish(with: Self.explain(error)) }
                    }
                }
            }
        } onCancel: {
            Task { @MainActor [weak self] in
                if self?.session == token { self?.finish(with: CancellationError()) }
            }
        }
    }

    static func format(size: CGSize, pixelScale: CGFloat, compact: Bool) -> (Int, Int, Int32) {
        let scale = min(pixelScale, (compact ? 1600 : 2560) / max(1, size.width, size.height))
        return (max(2, Int(size.width * scale / 2) * 2),
                max(2, Int(size.height * scale / 2) * 2), compact ? 15 : 30)
    }

    private func attach(_ display: SCDisplay, url: URL, compact: Bool) async throws {
        let filter = SCContentFilter(display: display, excludingWindows: [])
        let config = SCStreamConfiguration()
        let size = filter.contentRect.size
        guard size.width > 0, size.height > 0 else { throw Failure("The display has no visible area.") }
        // Bound encoder work on Retina and ultrawide displays. Preserve the
        // viewport aspect ratio for the shared normalized crop coordinates.
        let (width, height, fps) = Self.format(size: size, pixelScale: CGFloat(filter.pointPixelScale), compact: compact)
        config.width = width
        config.height = height
        config.minimumFrameInterval = CMTime(value: 1, timescale: fps)
        config.showsCursor = true
        config.capturesAudio = false
        config.captureMicrophone = false

        let settings = SCRecordingOutputConfiguration()
        settings.outputURL = url
        settings.outputFileType = .mp4
        settings.videoCodecType = .h264
        let recorder = SCRecordingOutput(configuration: settings, delegate: self)
        let source = SCStream(filter: filter, configuration: config, delegate: self)
        try source.addRecordingOutput(recorder)
        output = recorder
        stream = source
        try await source.startCapture()
        // A start request can outlive a timeout or cancellation.
        if stream !== source { try? await source.stopCapture() }
    }

    func stop() async throws {
        guard session != nil else { return }
        guard let source = stream else {
            finish(with: CancellationError())
            return
        }
        try await withCheckedThrowingContinuation { continuation in
            closing.append(continuation)
            guard closing.count == 1 else { return }
            opening?.resume(throwing: CancellationError())
            opening = nil
            limit(seconds: 12, message: "The screen clip didn’t finish in time. It may be incomplete.")
            Task {
                do { try await source.stopCapture() }
                catch {
                    if stream === source { finish(with: Self.explain(error)) }
                }
            }
        }
    }

    private func limit(seconds: UInt64, message: String) {
        deadline?.cancel()
        deadline = Task { [weak self] in
            do { try await Task.sleep(nanoseconds: seconds * 1_000_000_000) }
            catch { return }
            self?.finish(with: Failure(message))
        }
    }

    private static func explain(_ error: Error) -> Error {
        let ns = error as NSError
        if ns.domain == SCStreamErrorDomain {
            switch ns.code {
            case SCStreamError.userDeclined.rawValue:
                return Failure("Allow Grapho in System Settings → Privacy & Security → Screen & System Audio Recording, then reopen it.")
            case SCStreamError.userStopped.rawValue, SCStreamError.systemStoppedStream.rawValue:
                return Failure("macOS stopped screen sharing. Check the local clip before using it.")
            default: break
            }
        }
        return error
    }

    private func finish(with error: Error?) {
        guard session != nil else { return }
        deadline?.cancel()
        deadline = nil
        let active = stream
        session = nil
        stream = nil
        output = nil
        destination = nil
        if let error {
            active?.stopCapture(completionHandler: nil)
            if opening == nil && closing.isEmpty { onError(error.localizedDescription) }
            opening?.resume(throwing: error)
            for waiter in closing { waiter.resume(throwing: error) }
        } else {
            for waiter in closing { waiter.resume() }
        }
        opening = nil
        closing.removeAll()
    }

    nonisolated func recordingOutputDidStartRecording(_ recordingOutput: SCRecordingOutput) {
        Task { @MainActor in
            guard output === recordingOutput, let waiting = opening else { return }
            deadline?.cancel()
            deadline = nil
            opening = nil
            waiting.resume()
        }
    }

    nonisolated func recordingOutputDidFinishRecording(_ recordingOutput: SCRecordingOutput) {
        Task { @MainActor in
            guard output === recordingOutput else { return }
            guard !closing.isEmpty else {
                finish(with: Failure("Screen recording ended unexpectedly. Check the saved clip."))
                return
            }
            guard let url = destination,
                  let size = try? url.resourceValues(forKeys: [.fileSizeKey]).fileSize, size > 0 else {
                finish(with: Failure("No screen frames were saved. Check available storage."))
                return
            }
            finish(with: nil)
        }
    }

    nonisolated func recordingOutput(_ recordingOutput: SCRecordingOutput, didFailWithError error: Error) {
        Task { @MainActor in
            if output === recordingOutput { finish(with: Self.explain(error)) }
        }
    }

    nonisolated func stream(_ source: SCStream, didStopWithError error: Error) {
        Task { @MainActor in
            if stream === source { finish(with: Self.explain(error)) }
        }
    }
}
