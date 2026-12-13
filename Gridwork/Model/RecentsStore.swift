import Foundation
import Observation

struct RecentItem: Codable, Identifiable, Hashable {
    enum Kind: String, Codable {
        case sample
        case file
    }

    static let sampleName = "Q1 Budget"

    var id = UUID()
    var name: String
    var kind: Kind
    var fileExtension: String
    var folder: String
    var bookmark: Data?
    var lastOpened: Date
}

/// The recents list, saved as JSON in Application Support.
@MainActor
@Observable
final class RecentsStore {
    private(set) var items: [RecentItem] = []
    @ObservationIgnored private let fileURL: URL
    private static let limit = 40

    init(resetForTesting: Bool) {
        let support = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
        try? FileManager.default.createDirectory(at: support, withIntermediateDirectories: true)
        fileURL = support.appendingPathComponent(resetForTesting ? "recents-uitest.json" : "recents.json")
        if resetForTesting {
            try? FileManager.default.removeItem(at: fileURL)
        }
        load()
    }

    func record(name: String, fileExtension: String, folder: String, bookmark: Data?) {
        items.removeAll { $0.kind == .file && $0.name == name && $0.folder == folder && $0.fileExtension == fileExtension }
        items.insert(RecentItem(name: name, kind: .file, fileExtension: fileExtension, folder: folder,
                                bookmark: bookmark, lastOpened: .now), at: 0)
        if items.count > Self.limit { items.removeLast(items.count - Self.limit) }
        save()
    }

    func touchSample() {
        guard let i = items.firstIndex(where: { $0.kind == .sample }) else { return }
        var item = items.remove(at: i)
        item.lastOpened = .now
        items.insert(item, at: 0)
        save()
    }

    func remove(_ item: RecentItem) {
        items.removeAll { $0.id == item.id }
        save()
    }

    private func load() {
        if let data = try? Data(contentsOf: fileURL),
           let decoded = try? JSONDecoder().decode([RecentItem].self, from: data) {
            items = decoded
        } else {
            // First launch: offer the sample so the screen isn't empty.
            items = [RecentItem(name: RecentItem.sampleName, kind: .sample, fileExtension: "gridwork",
                                folder: "Sample", bookmark: nil, lastOpened: .now)]
            save()
        }
    }

    private func save() {
        guard let data = try? JSONEncoder().encode(items) else { return }
        try? data.write(to: fileURL, options: .atomic)
    }
}
