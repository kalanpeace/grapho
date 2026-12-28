// Reproduce caption delivery latency without a microphone. Build with
// swiftc -O -parse-as-library tools/measure_speech.swift -o /tmp/measure-speech
// Input: one generated phrase, 16 kHz mono PCM S16LE WAV, with quiet margins.
import AVFoundation
import Speech

@main struct SpeechDelay {
    static func now() -> Double { ProcessInfo.processInfo.systemUptime }
    static func measure(_ path: String, block: Int) async throws {
        let file = try AVAudioFile(forReading: URL(fileURLWithPath:path), commonFormat:.pcmFormatInt16, interleaved:false)
        let fmt = file.processingFormat
        precondition(fmt.channelCount == 1 && fmt.sampleRate == 16000 && file.length <= 30*16000)
        let all = AVAudioPCMBuffer(pcmFormat:fmt,frameCapacity:AVAudioFrameCount(file.length))!
        try file.read(into:all)
        let samples = UnsafeBufferPointer(start:all.int16ChannelData![0],count:Int(all.frameLength))
        let onset = Double(samples.firstIndex { abs(Int($0)) > 512 }!)/16
        let done = Double(samples.lastIndex { abs(Int($0)) > 512 }!)/16
        file.framePosition = 0
        #if DICTATION
        let model = DictationTranscriber(locale: Locale(identifier:"en-US"), contentHints: [],
                                          transcriptionOptions: [], reportingOptions:[.volatileResults, .frequentFinalization],
                                          attributeOptions:[.audioTimeRange])
        if await AssetInventory.status(forModules:[model]) != .installed {
            guard ProcessInfo.processInfo.environment["VOICE_SKETCH_INSTALL_DICTATION"] == "1",
                  let request = try await AssetInventory.assetInstallationRequest(supporting:[model]) else {
                print("Local US English dictation model unavailable.")
                exit(2)
            }
            try await request.downloadAndInstall()
        }
        #else
        let model = SpeechTranscriber(locale: Locale(identifier:"en-US"), preset:.timeIndexedProgressiveTranscription)
        #endif
        let analyzer = SpeechAnalyzer(modules:[model])
        let (audio,input) = AsyncStream.makeStream(of:AnalyzerInput.self)
        try await analyzer.prepareToAnalyze(in:fmt)
        try await analyzer.start(inputSequence:audio)
        let zero = now()
        let reader = Task {
            var draft: Double?
            var stamp: Double?
            var final: Double?
            var text = ""
            var updates = 0
            for try await result in model.results {
                let at = (now()-zero)*1000
                let phrase = String(result.text.characters).trimmingCharacters(in:.whitespacesAndNewlines)
                if phrase.isEmpty { continue }
                draft = draft ?? at
                updates += 1
                if result.isFinal {
                    if stamp == nil {
                        stamp = result.text.runs.compactMap { $0.audioTimeRange?.start.seconds }.first.map { $0*1000 }
                    }
                    final = at
                    text += " " + phrase
                }
            }
            guard let draft, let final, let stamp else { throw NSError(domain:"MissingCaption",code:1) }
            let row: [String:Any] = ["file":URL(fileURLWithPath:path).lastPathComponent,
                                      "packet_ms":Double(block)/16, "onset_ms":onset, "last_sound_ms":done,
                                      "first_result_after_onset_ms":draft-onset, "final_after_last_sound_ms":final-done,
                                      "raw_first_word_minus_onset_ms":stamp-onset, "results":updates,
                                      "text":text.trimmingCharacters(in:.whitespacesAndNewlines)]
            print(String(decoding:try JSONSerialization.data(withJSONObject:row),as:UTF8.self))
            fflush(stdout)
        }
        while file.framePosition < file.length {
            let buffer = AVAudioPCMBuffer(pcmFormat:fmt,frameCapacity:AVAudioFrameCount(block))!
            try file.read(into:buffer)
            let delay = zero + Double(file.framePosition)/16000 - now()
            if delay > 0 { try await Task.sleep(nanoseconds:UInt64(delay * 1e9)) }
            input.yield(AnalyzerInput(buffer:buffer))
        }
        input.finish()
        try await analyzer.finalizeAndFinishThroughEndOfInput()
        try await reader.value
    }
    static func main() async throws {
        // Alternate ordering to avoid assigning all cold starts to one size.
        for (index, path) in CommandLine.arguments.dropFirst().enumerated() {
            for block in index % 2 == 0 ? [1365,320] : [320,1365] {
                do { try await measure(path,block:block) }
                catch { fputs("Speech measurement failed: \(error.localizedDescription)\n",stderr); exit(1) }
            }
        }
    }
}
