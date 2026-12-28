import AppKit

extension SketchApp {
    @objc func toggleCompact(_ item: NSMenuItem) {
        guard !recording, !switching else { return }
        compactVideo.toggle()
        UserDefaults.standard.set(!compactVideo, forKey: "FullResolutionVideo")
        syncMenu()
        note(compactVideo ? "Compact video · 1,600 px · up to 15 fps" : "Detailed video · 2,560 px · up to 30 fps")
    }

    @objc func offerTrial() {
        guard !switching, !finishing, !speaking, !micBusy, !recording,
              directory != nil, overlayWindow == nil, window.attachedSheet == nil else {
            note("Return to paper and stop any active capture before the test.")
            return
        }
        cancelOffer()
        let alert = NSAlert()
        alert.messageText = "Try a 3-minute sketch"
        let detail = compactVideo ? "Compact video · up to 1,600 px and 15 fps" : "Detailed video · up to 2,560 px and 30 fps"
        alert.informativeText = """
        Start records this display and transcribes your microphone on this Mac. Hide anything private first. The app saves a silent video, timed words and ink. Nothing is sent automatically.

        Drag to draw. Or aim with two fingers, then lift one to draw. Space lets you use the app underneath. Click the pen to resume.

        \(detail). Both inputs stop after three minutes or when you click Stop. Then choose Finish & copy.
        """
        alert.addButton(withTitle: "Start test")
        alert.addButton(withTitle: "Later")
        alert.buttons[0].keyEquivalent = ""
        alert.buttons[1].keyEquivalent = "\u{1b}"
        alert.beginSheetModal(for: window) { [weak self] answer in
            if answer == .alertFirstButtonReturn { self?.startTrial() }
        }
    }

    private func startTrial() {
        guard !switching, !finishing, directory != nil, !micBusy, !speaking,
              !recording, overlayWindow == nil else { return }
        guard CGPreflightScreenCaptureAccess() else {
            requestPermissions()
            note("Allow Screen Recording and reopen. Choose Board → 3-minute test… to retry.", delay: 18)
            return
        }
        showScreen()
        guard overlayWindow != nil else { return }
        micBusy = true; switching = true; refresh()
        Task {
            defer { switching = false; micBusy = false; refresh() }
            do {
                try await mic.start { [weak self] in self?.time ?? 0 }
                speaking = true
                refresh()
                try await startScreen()
                guard speaking else { throw fail("The microphone stopped during setup.") }
                let stop = DispatchWorkItem { [weak self] in self?.endTrial() }
                testStop = stop
                DispatchQueue.main.asyncAfter(deadline: .now()+180, execute: stop)
            } catch {
                try? await stopScreen()
                try? await mic.stop()
                speaking = false; closeOverlay()
                if window.attachedSheet == nil { report(error.localizedDescription) }
            }
        }
    }

    func cancelTrialDeadline() {
        testStop?.cancel()
        testStop = nil
    }

    func endTrial() {
        guard testStop != nil, !finishing else { return }
        cancelTrialDeadline()
        overlay.stopTouch()
        switching = true; micBusy = true; refresh()
        Task {
            // Stop capture before waiting for speech recognition to drain.
            let stopVoice = Task { try await self.mic.stop() }
            var problem: Error?
            do { try await stopScreen() } catch { problem = error }
            do { try await stopVoice.value } catch { problem = problem ?? error }
            speaking = false; switching = false; micBusy = false
            closeOverlay()
            if let problem { report(problem.localizedDescription) }
            else { note("Test stopped. Choose Finish & copy to save and share the local reference.", delay: 30) }
        }
    }
}
