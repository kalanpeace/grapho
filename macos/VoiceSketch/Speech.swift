import AVFoundation
import Speech

private struct VoiceError: LocalizedError {
    let message: String
    init(_ message: String) { self.message = message }
    var errorDescription: String? { message }
}

// AVAudioEngine delivers buffers on its own callback thread. Never run a speech
// model on this thread or retain an engine-owned buffer after the callback.
private final class SpeechInput {
    private let converter: AVAudioConverter
    private let continuation: AsyncStream<AnalyzerInput>.Continuation
    private let failed: @Sendable (Error) -> Void

    init(source: AVAudioFormat, target: AVAudioFormat,
         continuation: AsyncStream<AnalyzerInput>.Continuation, failed: @escaping @Sendable (Error) -> Void) throws {
        guard source.sampleRate > 0, source.channelCount > 0,
              let converter = AVAudioConverter(from: source, to: target) else {
            throw VoiceError("Choose an available microphone in Sound settings.")
        }
        converter.primeMethod = .none
        self.converter = converter
        self.continuation = continuation
        self.failed = failed
    }

    func tap(_ input: AVAudioPCMBuffer, _: AVAudioTime) {
        guard input.frameLength > 0 else { return }
        guard input.format == converter.inputFormat else {
            failed(VoiceError("The microphone changed. Start the mic again."))
            return
        }
        let format = converter.outputFormat
        let samples = Double(input.frameLength) * format.sampleRate / input.format.sampleRate
        guard let output = AVAudioPCMBuffer(pcmFormat: format, frameCapacity: UInt32(ceil(samples)) + 1) else {
            failed(VoiceError("Couldn’t allocate a speech buffer."))
            return
        }
        var consumed = false
        var error: NSError?
        let status = converter.convert(to: output, error: &error) { _, state in
            if consumed { state.pointee = .noDataNow; return nil }
            consumed = true
            state.pointee = .haveData
            return input
        }
        if let error { failed(error); return }
        if status == .error { failed(VoiceError("Couldn’t convert microphone audio.")); return }
        guard output.frameLength > 0 else { return }
        // Dropping audio silently would shift later words onto the wrong marks.
        if case .dropped = continuation.yield(AnalyzerInput(buffer: output)) {
            failed(VoiceError("Transcription fell behind the microphone. Start the mic again."))
        }
    }
}

// A conservative pause hint for live captions only. A sequence needs at
// least 80 ms of speech-level energy followed by 820 ms of quiet. Loud
// backgrounds fall back to Apple's normal phrase detection.
struct CaptionPause {
    private var voiced = 0
    private var quiet = 0

    mutating func observe(_ energy: Double) -> Bool {
        if energy > 0.00001 { voiced = min(voiced + 1, 8) }
        if energy >= 0.0000025 { quiet = 0; return false }
        guard quiet < 82 else { return false }
        quiet += 1
        guard quiet == 82 else { return false }
        defer { voiced = 0 }
        return voiced == 8
    }
}

// Only 10 ms mean-square levels are retained, at most 30 seconds per take.
// The analyzer pulls this sequence away from the microphone callback.
private actor SpeechLevels {
    private var levels = [Double](repeating: 0, count: 3000)
    private var completed = 0, partial = 0
    private var energy = 0.0
    private var pause = CaptionPause()
    private let file: AVAudioFile?
    // The display consumes one scalar from the existing energy history.
    // No recognized words, audio buffers or meter values are persisted here.
    private var lastSignal: TimeInterval = 0
    func meter() -> Double {
        guard completed > 0, ProcessInfo.processInfo.systemUptime - lastSignal < 0.2 else { return 0 }
        let peak = (max(0,completed-9)..<completed).map { levels[$0 % levels.count] }.max() ?? 0
        return VoiceCapture.normalizedSignal(peak)
    }

    init(file url: URL? = nil) {
        file = url.flatMap { try? AVAudioFile(forReading: $0, commonFormat: .pcmFormatInt16, interleaved: false) }
    }

    func observe(_ input: AnalyzerInput, onPause: (@Sendable (Int) -> Void)? = nil) -> AnalyzerInput {
        let buffer = input.buffer
        let n = Int(buffer.format.sampleRate / 100)
        guard buffer.format.channelCount == 1, n > 0, n * 100 == Int(buffer.format.sampleRate),
              let samples = buffer.int16ChannelData?[0] else { return input }
        lastSignal = ProcessInfo.processInfo.systemUptime
        for i in 0..<Int(buffer.frameLength) {
            let x = Double(samples[i]) / 32768
            energy += x*x
            partial += 1
            if partial == n {
                levels[completed % levels.count] = energy / Double(n)
                completed += 1
                if let onPause, pause.observe(energy / Double(n)) {
                    // Leave the most recent 180 ms alone in case speech resumes.
                    onPause(completed - 18)
                }
                partial = 0
                energy = 0
            }
        }
        return input
    }

    // Only trim a substantial quiet lead-in to the first word of a final segment.
    // Leave noisy starts, isolated clicks, short words and missing history alone.
    func onset(start: Int, end: Int) -> Int? {
        let first = (start + 9) / 10
        let limit = min(first + 100, end / 10)
        guard limit - first >= 14 else { return nil }
        if let file {
            // File QA reads just this word, even on recordings longer than the ring.
            let n = Int(file.processingFormat.sampleRate / 100)
            let count = AVAudioFrameCount((limit - first) * n)
            guard let buffer = AVAudioPCMBuffer(pcmFormat: file.processingFormat, frameCapacity: count) else { return nil }
            file.framePosition = AVAudioFramePosition(first * n)
            do { try file.read(into: buffer, frameCount: count) } catch { return nil }
            completed = first
            partial = 0
            energy = 0
            _ = observe(AnalyzerInput(buffer: buffer))
        }
        guard first >= completed - levels.count, limit <= completed else { return nil }
        func level(_ i: Int) -> Double { levels[i % levels.count] }
        // At least 80 ms below -58 dBFS, then 30 ms above -42 dBFS within
        // the next 60 ms. Keep one frame of pre-roll for soft consonants.
        guard let rise = (first..<limit).first(where: { level($0) > 1.585e-6 }),
              rise - first >= 8, rise + 6 <= limit,
              (rise..<(rise + 6)).filter({ level($0) > 6.31e-5 }).count >= 3 else { return nil }
        return (rise - 1) * 10
    }
}

@MainActor
final class VoiceCapture {
    var onText: (String) -> Void = { _ in }
    var liveCaptions: () -> Bool = { false }
    var onSignal: (Double?) -> Void = { _ in }
    private var meterTask: Task<Void, Never>?
    nonisolated static func normalizedSignal(_ energy: Double) -> Double {
        guard energy.isFinite && energy > 0 else { return 0 }
        return min(1, max(0,(10*log10(energy)+55)/42))
    }
    var onCue: ([String: Any]) -> Void = { _ in }
    var onError: (String) -> Void = { _ in }

    private var starting: UUID?
    private var engine: AVAudioEngine?
    private var changes: NSObjectProtocol?
    private var speech: SpeechStream?
    private var draining: Task<Void, Error>?

    private static func transcriber() async throws -> SpeechTranscriber {
        guard SpeechTranscriber.isAvailable else {
            throw VoiceError("Apple’s local speech recognizer is unavailable on this Mac.")
        }
        let model = SpeechStream.primaryModel()
        if let request = try await AssetInventory.assetInstallationRequest(supporting: [model]) {
            try await request.downloadAndInstall()
        }
        return model
    }

    // The analyzer starts at zero on every mic activation. Move words and
    // phrases onto the same board clock, preserving spaces for phrase joins.
    fileprivate static func cue(_ result: SpeechTranscriber.Result, offset: Int, levels: SpeechLevels) async -> [String: Any]? {
        guard result.isFinal else { return nil }
        let text = result.text
        let value = String(text.characters).trimmingCharacters(in: .whitespacesAndNewlines)
        guard !value.isEmpty else { return nil }
        func ms(_ time: CMTime) -> Int { offset + max(0, Int((time.seconds * 1000).rounded())) }
        var words = [[String: Any]]()
        for run in text.runs {
            guard let range = run.audioTimeRange,
                  range.start.isNumeric, range.end.isNumeric else { continue }
            let start = ms(range.start), end = ms(range.end)
            var word: [String: Any] = ["text": String(text[run.range].characters), "from_ms": start, "to_ms": end]
            if words.isEmpty, let adjusted = await levels.onset(start: start - offset, end: end - offset) {
                word["source_from_ms"] = start
                word["from_ms"] = offset + adjusted
            }
            words.append(word)
        }
        guard result.range.start.isNumeric, result.range.end.isNumeric else { return nil }
        // Privacy checks use the original segment start, even when the first word moved.
        return ["text": value, "from_ms": ms(result.range.start), "to_ms": ms(result.range.end),
                "timing": "source", "language": "en-US", "words": words]
    }

    func start(clock: @escaping () -> Int) async throws {
        guard starting == nil, engine == nil, draining == nil else {
            throw VoiceError("The microphone is already in use by this board.")
        }
        let id = UUID()
        starting = id
        defer { if starting == id { starting = nil } }
        guard await AVCaptureDevice.requestAccess(for: .audio) else {
            throw VoiceError("Allow Grapho in System Settings › Privacy & Security › Microphone.")
        }
        guard starting == id, !Task.isCancelled else { throw CancellationError() }
        let model = try await Self.transcriber()
        let speech = try await SpeechStream.open(model)
        do {
            guard starting == id, !Task.isCancelled else { throw CancellationError() }

            let engine = AVAudioEngine()
            let sourceID = ObjectIdentifier(engine)
            let microphone = engine.inputNode
            let source = microphone.outputFormat(forBus: 0)
            let tap = try speech.tap(source: source) { [weak self] error in
                Task { @MainActor in
                    if let engine = self?.engine, ObjectIdentifier(engine) == sourceID {
                        self?.interrupted(engine, error: error)
                    }
                }
            }
            microphone.installTap(onBus: 0, bufferSize: 4096, format: nil, block: tap)
            engine.prepare()
            let offset = clock()
            do { try engine.start() }
            catch { microphone.removeTap(onBus: 0); throw error }
            self.engine = engine
            meterTask = Task { [weak self, weak engine] in
                while !Task.isCancelled {
                    let value = await speech.meter()
                    guard !Task.isCancelled, let engine, self?.engine === engine else { return }
                    self?.onSignal(value)
                    try? await Task.sleep(nanoseconds: 50_000_000)
                }
            }
            speech.liveCaptions = liveCaptions
            self.speech = speech
            self.changes = NotificationCenter.default.addObserver(
                forName: .AVAudioEngineConfigurationChange, object: engine, queue: .main
            ) { [weak self] _ in
                Task { @MainActor in
                    if let engine = self?.engine, ObjectIdentifier(engine) == sourceID, !engine.isRunning {
                        self?.interrupted(engine, error: VoiceError("The microphone changed. Start the mic again."))
                    }
                }
            }
            speech.listen(offset: offset, clock: clock,
                          onText: { [weak self] text, _ in self?.onText(text) },
                          onCue: { [weak self] cue in self?.onCue(cue) },
                          interrupted: { [weak self, weak engine] error in
                              if let engine { self?.interrupted(engine, error: error) }
                          })
        } catch {
            await speech.cancel()
            throw error
        }
    }

    private func interrupted(_ source: AVAudioEngine, error: Error) {
        guard source === engine else { return }
        Task {
            guard source === self.engine else { return }
            try? await self.stop()
            self.onError(error.localizedDescription)
        }
    }

    func stop() async throws {
        starting = nil
        meterTask?.cancel(); meterTask = nil
        onSignal(nil)
        if let draining { return try await draining.value }
        guard let engine, let speech else { return }
        if let changes { NotificationCenter.default.removeObserver(changes) }
        changes = nil
        self.engine = nil
        engine.inputNode.removeTap(onBus: 0)
        engine.stop()
        self.speech = nil
        // Finish and Copy must see the final words even if Stop is already running.
        let drain = Task { try await speech.finish() }
        draining = drain
        defer { draining = nil }
        try await drain.value
    }

    // Exercise the same model and word alignment without requesting a mic.
    static func transcribeFile(_ url: URL) async throws -> [[String: Any]] {
        let file = try AVAudioFile(forReading: url)
        let model = try await transcriber()
        let analyzer = SpeechAnalyzer(modules: [model])
        let levels = SpeechLevels(file: url)
        let read = Task {
            var cues = [[String: Any]]()
            for try await result in model.results {
                if let segment = await cue(result, offset: 0, levels: levels) { cues.append(segment) }
            }
            return cues
        }
        do {
            if let last = try await analyzer.analyzeSequence(from: file) {
                try await analyzer.finalizeAndFinish(through: last)
            } else {
                await analyzer.cancelAndFinishNow()
                read.cancel()
                return []
            }
            return try await read.value
        } catch {
            await analyzer.cancelAndFinishNow()
            read.cancel()
            throw error
        }
    }
}

// Both result streams arrive on the main actor. A draft can lead each new
// phrase, but it must never replace the primary's text or revive old words.
struct SpeechPreview {
    private var finalizedThrough = CMTime.zero
    private var primaryInFlight = false
    private var firstPreview: Int?

    mutating func acceptDraft(_ range: CMTimeRange, at received: Int) -> Bool {
        guard !primaryInFlight, range.start.isNumeric, range.end.isNumeric,
              range.end > range.start, range.start >= finalizedThrough else { return false }
        firstPreview = firstPreview ?? received
        return true
    }

    mutating func primary(_ range: CMTimeRange, final: Bool, hasText: Bool, at received: Int) -> Int {
        if hasText {
            primaryInFlight = true
            firstPreview = firstPreview ?? received
        }
        let first = firstPreview ?? received
        if final {
            // Without a trustworthy boundary it isn't safe to show more drafts.
            finalizedThrough = range.end.isNumeric ? max(finalizedThrough, range.end) : .positiveInfinity
            primaryInFlight = false
            firstPreview = nil
        }
        return first
    }
}

// The mic and the file-only timing check use the same stream, conversion,
// draft handoff and final cue delivery. Only the caller supplies audio.
@MainActor
final class SpeechStream {
    private let model: SpeechTranscriber
    private let draft: DictationTranscriber?
    private let format: AVAudioFormat
    private let levels = SpeechLevels()
    private let analyzer: SpeechAnalyzer
    private let stream: AsyncStream<AnalyzerInput>.Continuation
    private var reader: Task<Void, Error>?
    private var drafts: Task<Void, Never>?
    var liveCaptions: () -> Bool = { false }
    private var stopping = false
    private var finalizing = false
    var usesDrafts: Bool { draft != nil }

    static func primaryModel() -> SpeechTranscriber {
        SpeechTranscriber(locale: Locale(identifier: "en-US"), preset: .timeIndexedProgressiveTranscription)
    }

    static func open(_ model: SpeechTranscriber, enableDrafts: Bool = true) async throws -> SpeechStream {
        guard let format = await SpeechAnalyzer.bestAvailableAudioFormat(compatibleWith: [model]) else {
            throw VoiceError("Apple Speech did not provide a compatible audio format.")
        }
        // Only use an existing on-device Dictation model. Never request or
        // reserve extra assets, or change the primary's audio format.
        if enableDrafts, let locale = model.selectedLocales.first,
           await DictationTranscriber.installedLocales.contains(locale) {
            let draft = DictationTranscriber(locale: locale, preset: .progressiveShortDictation)
            if await SpeechAnalyzer.bestAvailableAudioFormat(compatibleWith: [model, draft]) == format {
                do {
                    return try await SpeechStream(model, format: format, draft: draft)
                } catch {
                    // Cancelling an analyzer can close its module result streams.
                    // Retry before the mic starts, with a fresh primary module.
                    try Task.checkCancellation()
                    return try await SpeechStream(primaryModel(), format: format, draft: nil)
                }
            }
        }
        return try await SpeechStream(model, format: format, draft: nil)
    }

    private init(_ model: SpeechTranscriber, format: AVAudioFormat, draft: DictationTranscriber?) async throws {
        self.model = model
        self.draft = draft
        self.format = format
        var modules: [any SpeechModule] = [model]
        if let draft { modules.append(draft) }
        analyzer = SpeechAnalyzer(modules: modules)
        let (audio, sink) = AsyncStream.makeStream(of: AnalyzerInput.self, bufferingPolicy: .bufferingOldest(64))
        stream = sink
        do {
            try await analyzer.prepareToAnalyze(in: format)
            try await analyzer.start(inputSequence: audio.map { [levels, weak self] in
                await levels.observe($0) { [weak self] ticks in
                    Task { @MainActor in await self?.settle(through: ticks) }
                }
            })
        } catch {
            sink.finish()
            await analyzer.cancelAndFinishNow()
            throw error
        }
    }

    // Keep the audio sequence running while the model finalizes an earlier
    // pause. Only SpeechTranscriber final results can enter the live feed.
    private func settle(through ticks: Int) async {
        guard liveCaptions(), !stopping, !finalizing else { return }
        finalizing = true
        defer { finalizing = false }
        try? await analyzer.finalize(through: CMTime(value: Int64(ticks), timescale: 100))
    }

    func meter() async -> Double { await levels.meter() }

    func tap(source: AVAudioFormat, failed: @escaping @Sendable (Error) -> Void) throws -> AVAudioNodeTapBlock {
        try SpeechInput(source: source, target: format, continuation: stream, failed: failed).tap
    }

    func listen(offset: Int, clock: @escaping () -> Int,
                onText: @escaping (String, Bool) -> Void, onCue: @escaping ([String: Any]) -> Void,
                interrupted: @escaping (Error) -> Void) {
        var preview = SpeechPreview()
        if let draft {
            drafts = Task {
                do {
                    for try await result in draft.results {
                        guard !Task.isCancelled else { return }
                        let line = String(result.text.characters).trimmingCharacters(in: .whitespacesAndNewlines)
                        if !line.isEmpty, preview.acceptDraft(result.range, at: clock()) {
                            // Even a Dictation final is only transient display text.
                            onText(line, true)
                        }
                    }
                } catch {
                    // An optional preview failure must not interrupt the primary.
                }
            }
        }
        reader = Task { [model, levels] in
            do {
                for try await result in model.results {
                    let received = clock()
                    let line = String(result.text.characters).trimmingCharacters(in: .whitespacesAndNewlines)
                    let first = preview.primary(result.range, final: result.isFinal, hasText: !line.isEmpty, at: received)
                    if !line.isEmpty { onText(line, false) }
                    if var cue = await VoiceCapture.cue(result, offset: offset, levels: levels) {
                        // Only display receipt time can come from a draft. Source
                        // time, words, share eligibility and final text never do.
                        cue["first_preview_ms"] = first
                        cue["final_received_ms"] = received
                        onCue(cue)
                    }
                }
                interrupted(VoiceError("Speech recognition stopped."))
            } catch {
                interrupted(error)
                throw error
            }
        }
    }

    func cancel() async {
        stopping = true
        drafts?.cancel()
        stream.finish()
        await analyzer.cancelAndFinishNow()
        reader?.cancel()
        _ = await reader?.result
    }

    func finish() async throws {
        stopping = true
        drafts?.cancel()
        stream.finish()
        do {
            try await analyzer.finalizeAndFinishThroughEndOfInput()
            try await reader?.value
        } catch {
            await cancel()
            throw error
        }
    }
}
