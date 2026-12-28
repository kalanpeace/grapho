// From the repository root, using the generated macos_latency fixtures:
// swiftc -swift-version 5 -warnings-as-errors -O -parse-as-library macos/VoiceSketch/Speech.swift macos/VoiceSketch/tools/native-speech/Verify.swift -o /tmp/check-speech
// /tmp/check-speech work/voice-speed --require-dual
// /tmp/check-speech work/voice-speed --joined test-15.wav hold-0.wav hold-6.wav
// /tmp/check-speech work/voice-speed --stop250 hold-2.wav
// /tmp/check-speech work/voice-speed --repeat-primary test-110.wav
// Also accepts a benchmark output directory containing only suite/. The
// default compares the primary-only stream with automatic draft selection.
// File input only. No microphone, playback, installation or permission requests.
// First preview and final receipt are measured from the first and last
// samples above 512/32768 respectively, using 4096-frame packets in real time.
import AVFoundation
import Speech

private func now() -> Double { ProcessInfo.processInfo.systemUptime * 1_000 }
private func tokens(_ text: String) -> [String] {
    let names = ["2nd": "second", "3": "three", "4th": "fourth", "1": "one"]
    return text.lowercased().split { !$0.isLetter && !$0.isNumber }.map { names[String($0)] ?? String($0) }
}

private func edits(_ reference: [String], _ actual: [String]) -> Int {
    var row = Array(0...actual.count)
    for (i, a) in reference.enumerated() {
        var next = [i + 1]
        for (j, b) in actual.enumerated() {
            next.append(min(row[j] + (a == b ? 0 : 1), row[j + 1] + 1, next[j] + 1))
        }
        row = next
    }
    return row.last!
}

private struct Clip {
    var packets = [(AVAudioPCMBuffer, Double)]()
    var first = Double.infinity
    var last = 0.0

    init(_ files: [URL]) throws {
        var frames = 0
        for url in files {
            let file = try AVAudioFile(forReading: url, commonFormat: .pcmFormatFloat32, interleaved: false)
            let format = file.processingFormat
            precondition(format.sampleRate == 48_000 && format.channelCount == 1 && file.length <= 60 * 48_000)
            while file.framePosition < file.length {
                let pcm = AVAudioPCMBuffer(pcmFormat: format, frameCapacity: 4096)!
                try file.read(into: pcm)
                for i in 0..<Int(pcm.frameLength) where abs(pcm.floatChannelData![0][i]) > 1.0 / 64 {
                    first = min(first, Double(frames + i) / 48)
                    last = Double(frames + i) / 48
                }
                frames += Int(pcm.frameLength)
                packets.append((pcm, Double(frames) / 48))
            }
        }
        precondition(first < last)
    }
}

private struct Trial {
    let setup, preview, final: Double
    let early: Bool
    let usedDrafts: Bool
    let draftCount: Int
    let draftsAfterFinal: Int
    let words: [String]
    let edits: Int
    let source: Data
}

@main private struct CheckSpeech {
    // A late draft or a Dictation final from the previous phrase cannot
    // replace primary text, including after the primary has finished.
    static func checkHandoff() {
        var gate = SpeechPreview()
        func span(_ a: Int64, _ b: Int64) -> CMTimeRange {
            CMTimeRange(start: CMTime(value: a, timescale: 1000), end: CMTime(value: b, timescale: 1000))
        }
        precondition(!gate.acceptDraft(.invalid, at: 0))
        precondition(gate.acceptDraft(span(0, 600), at: 700))
        precondition(gate.primary(span(0, 900), final: false, hasText: true, at: 950) == 700)
        precondition(!gate.acceptDraft(span(0, 1000), at: 1040))
        precondition(gate.primary(span(0, 1500), final: true, hasText: true, at: 1600) == 700)
        precondition(!gate.acceptDraft(span(1400, 1600), at: 1700))
        precondition(gate.acceptDraft(span(1500, 2000), at: 2100))
        precondition(gate.primary(span(1500, 2300), final: true, hasText: true, at: 2400) == 2100)
        precondition(gate.primary(.invalid, final: true, hasText: false, at: 2500) == 2500)
        precondition(!gate.acceptDraft(span(2600, 3100), at: 3200))
    }

    @MainActor static func run(_ clip: Clip, expected: [String], drafts: Bool, stop: Bool) async throws -> Trial {
        let start = now()
        let stream = try await SpeechStream.open(SpeechStream.primaryModel(), enableDrafts: drafts)
        let format = clip.packets[0].0.format
        let tap = try stream.tap(source: format) { fatalError($0.localizedDescription) }
        let time = AVAudioTime(sampleTime: 0, atRate: format.sampleRate)
        var cues = [[String: Any]]()
        var display = [(text: String, draft: Bool, received: Int)]()
        var finishing = false
        var draftsAfterFinal = 0
        let offset = 23_000
        let zero = now()
        func clock() -> Int { offset + Int((now() - zero).rounded()) }
        stream.listen(offset: offset, clock: clock, onText: { text, draft in
            display.append((text, draft, clock()))
            if draft && !cues.isEmpty { draftsAfterFinal += 1 }
        }, onCue: { cue in
            precondition(cue["timing"] as? String == "source" && cue["language"] as? String == "en-US")
            precondition((cue["from_ms"] as! Int) >= offset)
            precondition((cue["first_preview_ms"] as! Int) <= (cue["final_received_ms"] as! Int))
            precondition(display.last { !$0.draft }?.text == cue["text"] as? String)
            cues.append(cue)
        }, interrupted: { error in
            precondition(finishing, error.localizedDescription)
        })
        let release = stop ? clip.last + 250 : Double.infinity
        for (pcm, end) in clip.packets {
            let delay = zero + min(end, release) - now()
            if delay > 0 { try await Task.sleep(nanoseconds: UInt64(delay * 1_000_000)) }
            if end > release { break }
            tap(pcm, time)
        }
        finishing = true
        try await stream.finish()
        guard let first = display.first, let last = cues.last else { fatalError("No final speech") }
        precondition(abs(first.received - (cues.first!["first_preview_ms"] as! Int)) <= 5)
        let words = tokens(cues.map { $0["text"] as! String }.joined(separator: " "))
        let source = cues.map { $0.filter { $0.key != "first_preview_ms" && $0.key != "final_received_ms" } }
        let data = try JSONSerialization.data(withJSONObject: source, options: [.sortedKeys])
        return Trial(setup: zero - start, preview: Double(first.received - offset) - clip.first,
                     final: Double((last["final_received_ms"] as! Int) - offset) - clip.last,
                     early: first.draft, usedDrafts: stream.usesDrafts, draftCount: display.filter(\.draft).count,
                     draftsAfterFinal: draftsAfterFinal, words: words, edits: edits(expected, words), source: data)
    }

    // Apple may vary end-of-speech estimates across runs. Keep those
    // differences visible separately from edits to the recognized words.
    static func reportDifferences(_ primary: Data, _ automatic: Data) throws {
        func fields(_ data: Data) throws -> [String: String] {
            let cues = try JSONSerialization.jsonObject(with: data) as! [[String: Any]]
            var result = [String: String]()
            for (i, cue) in cues.enumerated() {
                for (field, value) in cue where field != "words" { result["cue\(i).\(field)"] = String(describing: value) }
                for (j, word) in (cue["words"] as! [[String: Any]]).enumerated() {
                    for (field, value) in word { result["cue\(i).word\(j).\(field)"] = String(describing: value) }
                }
            }
            return result
        }
        let a = try fields(primary), b = try fields(automatic)
        let different = Set(a.keys).union(b.keys).filter { a[$0] != b[$0] }.sorted()
        for key in different.prefix(6) {
            if key.hasSuffix("_ms") { print("  \(key) \(a[key] ?? "missing") → \(b[key] ?? "missing")") }
            else { print("  \(key) changed") }
        }
        if different.count > 6 { print("  \(different.count - 6) more changed fields") }
    }

    @MainActor static func main() async throws {
        checkHandoff()
        let args = CommandLine.arguments
        guard args.count >= 2 else { fatalError("Supply the generated fixture directory.") }
        let root = URL(fileURLWithPath: args[1], isDirectory: true)
        let reference = try JSONDecoder().decode([String: String].self,
            from: Data(contentsOf: root.appendingPathComponent("suite/reference.json")))
        let chosen = args.dropFirst(2).filter { !$0.hasPrefix("--") }
        let files = chosen.isEmpty ? reference.keys.sorted() : chosen
        precondition(files.allSatisfy { reference[$0] != nil && $0.hasSuffix(".wav") && !$0.contains("/") })
        let groups = args.contains("--joined") ? [files] : files.map { [$0] }
        guard SpeechTranscriber.isAvailable else {
            fputs("Apple Speech is unavailable.\n", stderr)
            exit(2)
        }
        let primary = SpeechStream.primaryModel()
        guard let locale = primary.selectedLocales.first, await SpeechTranscriber.installedLocales.contains(locale) else {
            fputs("The local English Speech model must already be installed.\n", stderr)
            exit(2)
        }
        var baseline = [Trial](), candidate = [Trial]()
        var count = 0, same = 0, identical = 0
        for (i, group) in groups.enumerated() {
            let clip = try Clip(group.map { name in
                let cue = root.appendingPathComponent("cues").appendingPathComponent(name)
                if name.hasPrefix("test-"), FileManager.default.fileExists(atPath: cue.path) { return cue }
                return root.appendingPathComponent("suite").appendingPathComponent(name)
            })
            let expected = group.flatMap { tokens(reference[$0]!) }
            count += expected.count
            for drafts in i.isMultiple(of: 2) ? [false, true] : [true, false] {
                let trial = try await run(clip, expected: expected, drafts: drafts && !args.contains("--repeat-primary"),
                                          stop: args.contains("--stop250"))
                if drafts && args.contains("--require-dual") && !trial.usedDrafts {
                    fputs("Local Dictation unavailable or incompatible. Primary-only fallback selected.\n", stderr)
                    exit(2)
                }
                if drafts { candidate.append(trial) } else { baseline.append(trial) }
            }
            let a = baseline[i], b = candidate[i]
            if a.words == b.words { same += 1 }
            if a.source == b.source { identical += 1 }
            print("\(group.joined(separator: "+")) first \(Int(a.preview))/\(Int(b.preview)) ms, " +
                  "final \(Int(a.final))/\(Int(b.final)) ms, edits \(a.edits)/\(b.edits), " +
                  "drafts \(b.draftCount) (\(b.draftsAfterFinal) after first cue), identical source \(a.source == b.source)")
            if a.source != b.source { try reportDifferences(a.source, b.source) }
            fflush(stdout)
        }
        func median(_ values: [Double]) -> Int {
            let v = values.sorted()
            return Int(((v[(v.count - 1) / 2] + v[v.count / 2]) / 2).rounded())
        }
        for (name, rows) in [("Primary", baseline), (args.contains("--repeat-primary") ? "Primary repeat" : "Automatic", candidate)] {
            print("\(name) median setup \(median(rows.map(\.setup))) ms, first \(median(rows.map(\.preview))) ms, " +
                  "final \(median(rows.map(\.final))) ms, \(rows.map(\.edits).reduce(0,+))/\(count) edits, " +
                  "\(rows.filter(\.usedDrafts).count) dual, \(rows.filter(\.early).count) drafts first")
        }
        print("Equal words \(same)/\(groups.count), identical source cues \(identical)/\(groups.count)")
        if same != groups.count { exit(1) }
    }
}
