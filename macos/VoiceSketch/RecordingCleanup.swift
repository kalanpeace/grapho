import AppKit

// Only newly recorded MP4s can enter this queue. Do not scan the library:
// imported boards, recovered drafts and earlier sessions are never eligible.
final class RecordingCleanup {
    private let defaults: UserDefaults
    private let key = "GraphoRecordingTrashQueue"
    private let optIn = "GraphoRecordingCleanup"
    private let queue = DispatchQueue(label: "Grapho.recordings", qos: .utility)
    private var candidates = Set<String>()
    static let delay: TimeInterval = 7 * 24 * 60 * 60

    init(defaults: UserDefaults = .standard) { self.defaults = defaults }

    var enabled: Bool { defaults.bool(forKey: optIn) }

    func setEnabled(_ value: Bool) {
        defaults.set(value, forKey: optIn)
        if !value {
            candidates.removeAll()
            queue.sync { defaults.removeObject(forKey: key) }
        }
    }

    func recordingStarted(_ name: String) {
        if enabled && name.range(of: #"^screen-[0-9]{2,}\.mp4\z"#, options: .regularExpression) != nil {
            candidates.insert(name)
        }
    }

    func reset() { candidates.removeAll() }

    private struct Identity: Codable, Equatable {
        let device: Int32
        let inode: UInt64
        let bytes: Int64
        let modified: Int
        let nanos: Int

        init?(_ url: URL) {
            var dir = stat(), file = stat()
            guard lstat(url.deletingLastPathComponent().path, &dir) == 0,
                  (dir.st_mode & S_IFMT) == S_IFDIR, dir.st_uid == getuid(),
                  lstat(url.path, &file) == 0, (file.st_mode & S_IFMT) == S_IFREG,
                  file.st_nlink == 1, file.st_uid == getuid(), file.st_size > 0 else { return nil }
            device = file.st_dev
            inode = file.st_ino
            bytes = file.st_size
            modified = file.st_mtimespec.tv_sec
            nanos = file.st_mtimespec.tv_nsec
        }
    }
    private struct Ticket: Codable {
        let path: String
        let identity: Identity
        let due: Date
    }

    private func read() -> [Ticket] {
        guard let bytes = defaults.data(forKey: key) else { return [] }
        return (try? JSONDecoder().decode([Ticket].self, from:bytes)) ?? []
    }
    private func write(_ tickets: [Ticket]) {
        if tickets.isEmpty { defaults.removeObject(forKey:key) }
        else if let data = try? JSONEncoder().encode(tickets) { defaults.set(data, forKey:key) }
    }

    // Called after the worker has sealed the board and renamed its folder.
    func saved(folder: String, at now: Date = Date()) {
        defer { reset() }
        guard enabled, !candidates.isEmpty, folder.hasPrefix("/") else { return }
        let base = URL(fileURLWithPath: folder, isDirectory: true)
        guard !base.lastPathComponent.hasPrefix("."), base.deletingLastPathComponent().lastPathComponent == "sketches",
              let data = try? Data(contentsOf:base.appendingPathComponent("manifest.json")),
              let manifest = try? JSONSerialization.jsonObject(with:data) as? Message,
              manifest["status"] as? String == "complete", manifest["id"] as? String == base.lastPathComponent,
              let media = manifest["media"] as? [Message] else { return }
        let clips = candidates.intersection(media.compactMap { $0["file"] as? String })
        let additions = clips.compactMap { name -> Ticket? in
            let url = base.appendingPathComponent(name)
            guard let identity = Identity(url) else { return nil }
            return Ticket(path:url.path, identity:identity, due:now.addingTimeInterval(Self.delay))
        }
        if !additions.isEmpty { queue.sync { write(read() + additions) } }
    }

    func check() {
        guard enabled else { return }
        queue.async { [self] in
            sweep(at:Date()) { url in
                try FileManager.default.trashItem(at:url, resultingItemURL:nil)
            }
        }
    }

    // The clock and move operation are injectable so tests never touch real Trash.
    func sweep(at now: Date, move: (URL) throws -> Void) {
        guard enabled else { return }
        let pending = read()
        let remaining = pending.filter { ticket in
            guard now >= ticket.due else { return true }
            let url = URL(fileURLWithPath:ticket.path)
            guard enabled, url.lastPathComponent.range(of:#"^screen-[0-9]{2,}\.mp4\z"#, options:.regularExpression) != nil,
                  url.deletingLastPathComponent().deletingLastPathComponent().lastPathComponent == "sketches",
                  Identity(url) == ticket.identity else { return false }
            do { try move(url); return false }
            catch { return true }
        }
        if remaining.count != pending.count { write(remaining) }
    }
}

extension SketchApp {
    @objc func toggleRecordingCleanup() {
        if cleanup.enabled {
            cleanup.setEnabled(false)
            syncMenu()
            note("Automatic cleanup off. Pending moves cancelled.")
            return
        }
        guard window.attachedSheet == nil else { return }
        let alert = NSAlert()
        alert.messageText = "Move new screen videos to Trash after 7 days?"
        alert.informativeText = """
        Grapho checks while open. Your earlier recordings, drawings and transcripts stay in place. Empty Trash to reclaim disk space.

        Turn this off to cancel pending moves.
        """
        alert.addButton(withTitle:"Cancel")
        alert.addButton(withTitle:"Enable for new videos")
        alert.beginSheetModal(for:overlayWindow ?? window) { [weak self] answer in
            guard answer == .alertSecondButtonReturn else { return }
            self?.cleanup.setEnabled(true)
            self?.syncMenu()
            self?.note("New screen videos will move to Trash 7 days after saving.")
        }
    }
}
