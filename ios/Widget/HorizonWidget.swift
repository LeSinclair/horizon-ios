// Horizon's home screen widget: the world played last (tap: horizonmc://continue opens it) and
// the favourite servers (else the last joined) with who's online, pinged here every 15 minutes
// (Server List Ping, as the multiplayer screen does). The app writes widget.json and the icons
// into the App Group folder when it goes to the background (game/widget.rs).
import Network
import SwiftUI
import WidgetKit

// MARK: - The app's data

struct Snapshot: Decodable {
    struct World: Decodable {
        let name: String
        let played: Double
    }
    struct Server: Decodable {
        let name: String
        let address: String
        let link: String
    }
    let updated: Double
    let world: World?
    let `continue`: String?
    let servers: [Server]
}

enum Shared {
    /// The App Group folder: `group.<the app's bundle id>` (sideloading stores rename the app and
    /// its group alike), else Info.plist's HorizonAppGroup.
    static var folder: URL? {
        var names: [String] = []
        if let id = Bundle.main.bundleIdentifier {
            // This extension is `<app>.widget`.
            let app = id.split(separator: ".").dropLast().joined(separator: ".")
            names.append("group.\(app)")
        }
        if let listed = Bundle.main.object(forInfoDictionaryKey: "HorizonAppGroup") as? String {
            names.append(listed)
        }
        for name in names {
            if let url = FileManager.default.containerURL(forSecurityApplicationGroupIdentifier: name) {
                return url
            }
        }
        return nil
    }

    static func snapshot() -> Snapshot? {
        guard let url = folder?.appendingPathComponent("widget.json"),
              let data = try? Data(contentsOf: url) else { return nil }
        return try? JSONDecoder().decode(Snapshot.self, from: data)
    }

    static func image(_ name: String) -> UIImage? {
        guard let url = folder?.appendingPathComponent(name) else { return nil }
        return UIImage(contentsOfFile: url.path)
    }
}

// MARK: - Server List Ping

struct Status {
    let online: Int
    let max: Int
}

enum Ping {
    static func varint(_ value: Int) -> Data {
        var v = UInt32(truncatingIfNeeded: value)
        var out = Data()
        repeat {
            var byte = UInt8(v & 0x7F)
            v >>= 7
            if v != 0 { byte |= 0x80 }
            out.append(byte)
        } while v != 0
        return out
    }

    /// A varint at `at`: its value and the index after it.
    static func readVarint(_ data: Data, _ at: Int) -> (Int, Int)? {
        var value = 0
        var i = at
        for shift in stride(from: 0, to: 35, by: 7) {
            guard i < data.count else { return nil }
            let b = data[data.startIndex + i]
            value |= Int(b & 0x7F) << shift
            i += 1
            if b & 0x80 == 0 { return (value, i) }
        }
        return nil
    }

    static func packet(_ body: Data) -> Data { varint(body.count) + body }

    static func split(_ address: String) -> (String, UInt16)? {
        if address.hasPrefix("friend:") { return nil }
        if let colon = address.lastIndex(of: ":"), !address.hasPrefix("["),
           let port = UInt16(address[address.index(after: colon)...]) {
            return (String(address[..<colon]), port)
        }
        return (address, 25565)
    }

    /// Players online and the maximum, or nil when the server doesn't answer within 4 s.
    static func status(_ address: String) async -> Status? {
        guard let (host, port) = split(address), let nwPort = NWEndpoint.Port(rawValue: port) else { return nil }
        let connection = NWConnection(host: NWEndpoint.Host(host), port: nwPort, using: .tcp)
        return await withCheckedContinuation { (done: CheckedContinuation<Status?, Never>) in
            let lock = NSLock()
            var finished = false
            func finish(_ s: Status?) {
                lock.lock(); defer { lock.unlock() }
                if finished { return }
                finished = true
                connection.cancel()
                done.resume(returning: s)
            }
            var buffer = Data()
            func receive() {
                connection.receive(minimumIncompleteLength: 1, maximumLength: 65536) { data, _, complete, error in
                    if let data { buffer.append(data) }
                    if let s = parse(buffer) { finish(s); return }
                    if complete || error != nil { finish(nil); return }
                    receive()
                }
            }
            connection.stateUpdateHandler = { state in
                switch state {
                case .ready:
                    var handshake = Data([0x00])
                    handshake += varint(-1)
                    let hostBytes = Data(host.utf8)
                    handshake += varint(hostBytes.count) + hostBytes
                    handshake += Data([UInt8(port >> 8), UInt8(port & 0xFF)])
                    handshake += varint(1)
                    let out = packet(handshake) + packet(Data([0x00]))
                    connection.send(content: out, completion: .contentProcessed { _ in })
                    receive()
                case .failed, .cancelled:
                    finish(nil)
                default:
                    break
                }
            }
            connection.start(queue: .global())
            DispatchQueue.global().asyncAfter(deadline: .now() + 4) { finish(nil) }
        }
    }

    /// The status response once all of it is in.
    static func parse(_ data: Data) -> Status? {
        guard let (length, start) = readVarint(data, 0), data.count >= start + length,
              let (id, afterId) = readVarint(data, start), id == 0,
              let (size, text) = readVarint(data, afterId), data.count >= text + size else { return nil }
        let json = data.subdata(in: (data.startIndex + text)..<(data.startIndex + text + size))
        guard let root = try? JSONSerialization.jsonObject(with: json) as? [String: Any],
              let players = root["players"] as? [String: Any] else { return nil }
        return Status(online: players["online"] as? Int ?? 0, max: players["max"] as? Int ?? 0)
    }
}

// MARK: - Timeline

struct ServerLine {
    let server: Snapshot.Server
    let status: Status?
    let icon: UIImage?
}

struct Entry: TimelineEntry {
    let date: Date
    let snapshot: Snapshot?
    let servers: [ServerLine]
}

struct Provider: TimelineProvider {
    func placeholder(in context: Context) -> Entry {
        Entry(date: Date(), snapshot: Snapshot(updated: 0, world: .init(name: "New World", played: Date().timeIntervalSince1970 - 3600), continue: nil,
                                                servers: [.init(name: "My server", address: "example.org", link: "")]),
              servers: [])
    }

    func getSnapshot(in context: Context, completion: @escaping (Entry) -> Void) {
        let s = Shared.snapshot()
        let lines = (s?.servers ?? []).enumerated().map { ServerLine(server: $1, status: nil, icon: Shared.image("server-\($0).png")) }
        completion(Entry(date: Date(), snapshot: s, servers: lines))
    }

    func getTimeline(in context: Context, completion: @escaping (Timeline<Entry>) -> Void) {
        let s = Shared.snapshot()
        let servers = s?.servers ?? []
        Task {
            var statuses = [Status?](repeating: nil, count: servers.count)
            await withTaskGroup(of: (Int, Status?).self) { group in
                for (i, server) in servers.enumerated() {
                    group.addTask { (i, await Ping.status(server.address)) }
                }
                for await (i, status) in group { statuses[i] = status }
            }
            let lines = servers.enumerated().map { ServerLine(server: $1, status: statuses[$0], icon: Shared.image("server-\($0).png")) }
            let entry = Entry(date: Date(), snapshot: s, servers: lines)
            completion(Timeline(entries: [entry], policy: .after(Date().addingTimeInterval(15 * 60))))
        }
    }
}

// MARK: - Views

enum Palette {
    static let background = Color(red: 0x16 / 255, green: 0x19 / 255, blue: 0x22 / 255)
    static let accent = Color(red: 0x9B / 255, green: 0x87 / 255, blue: 0xFF / 255)
    static let text = Color(red: 0xEC / 255, green: 0xEE / 255, blue: 0xF3 / 255)
    static let muted = Color(red: 0x8A / 255, green: 0x8F / 255, blue: 0x9C / 255)
    static let online = Color(red: 0x45 / 255, green: 0xC2 / 255, blue: 0x7A / 255)
}

extension View {
    @ViewBuilder func widgetBackground() -> some View {
        if #available(iOSApplicationExtension 17.0, *) {
            containerBackground(Palette.background, for: .widget)
        } else {
            padding().background(Palette.background)
        }
    }
}

struct Icon: View {
    let image: UIImage?
    let size: CGFloat
    var body: some View {
        Group {
            if let image {
                Image(uiImage: image).resizable().interpolation(.none)
            } else {
                // Horizon's mark: two bars and the horizon line.
                ZStack {
                    RoundedRectangle(cornerRadius: size * 0.2).fill(Palette.muted.opacity(0.25))
                    HStack(spacing: size * 0.25) {
                        Rectangle().fill(Palette.text).frame(width: size * 0.12, height: size * 0.56)
                        Rectangle().fill(Palette.text).frame(width: size * 0.12, height: size * 0.56)
                    }
                    Rectangle().fill(Palette.accent).frame(height: size * 0.07)
                }
            }
        }
        .frame(width: size, height: size)
        .clipShape(RoundedRectangle(cornerRadius: size * 0.2))
    }
}

struct WorldView: View {
    let world: Snapshot.World?
    let big: Bool
    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            Icon(image: Shared.image("world.png"), size: big ? 56 : 44)
            Spacer(minLength: 0)
            if let world {
                Text("Continue").font(.caption2.weight(.semibold)).foregroundColor(Palette.accent)
                Text(world.name).font(.headline).foregroundColor(Palette.text).lineLimit(2)
                Text(Date(timeIntervalSince1970: world.played), style: .relative)
                    .font(.caption2).foregroundColor(Palette.muted).lineLimit(1)
            } else {
                Text("Horizon").font(.headline).foregroundColor(Palette.text)
                Text("Play once and your world shows here").font(.caption2).foregroundColor(Palette.muted)
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .leading)
    }
}

struct ServerRow: View {
    let line: ServerLine
    var body: some View {
        HStack(spacing: 8) {
            Icon(image: line.icon, size: 26)
            VStack(alignment: .leading, spacing: 1) {
                Text(line.server.name).font(.caption.weight(.semibold)).foregroundColor(Palette.text).lineLimit(1)
                if let s = line.status {
                    Text("\(s.online)/\(s.max) online").font(.caption2).foregroundColor(Palette.online).lineLimit(1)
                } else {
                    Text("Offline").font(.caption2).foregroundColor(Palette.muted).lineLimit(1)
                }
            }
            Spacer(minLength: 0)
            Circle().fill(line.status == nil ? Palette.muted : Palette.online).frame(width: 7, height: 7)
        }
    }
}

struct HorizonWidgetView: View {
    @Environment(\.widgetFamily) var family
    let entry: Entry

    var continueURL: URL? { URL(string: entry.snapshot?.continue ?? "horizonmc://continue") }

    var body: some View {
        content.widgetBackground()
    }

    @ViewBuilder var content: some View {
        switch family {
        case .systemSmall:
            WorldView(world: entry.snapshot?.world, big: false).widgetURL(continueURL)
        case .systemMedium:
            HStack(spacing: 14) {
                link(continueURL) { WorldView(world: entry.snapshot?.world, big: false) }
                servers(limit: 3)
            }
        default:
            VStack(alignment: .leading, spacing: 12) {
                link(continueURL) { WorldView(world: entry.snapshot?.world, big: true) }
                    .frame(maxHeight: 150)
                Divider().background(Palette.muted)
                servers(limit: 4)
            }
        }
    }

    @ViewBuilder func link<V: View>(_ url: URL?, @ViewBuilder _ label: () -> V) -> some View {
        if let url { Link(destination: url, label: label) } else { label() }
    }

    @ViewBuilder func servers(limit: Int) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            if entry.servers.isEmpty {
                Text("Star a server in the multiplayer list to see it here")
                    .font(.caption2).foregroundColor(Palette.muted)
            }
            ForEach(Array(entry.servers.prefix(limit).enumerated()), id: \.offset) { _, line in
                link(URL(string: line.server.link)) { ServerRow(line: line) }
            }
            Spacer(minLength: 0)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}

@main
struct HorizonWidget: Widget {
    var body: some WidgetConfiguration {
        StaticConfiguration(kind: "HorizonWidget", provider: Provider()) { entry in
            HorizonWidgetView(entry: entry)
        }
        .configurationDisplayName("Horizon")
        .description("Jump back into your last world and see who's on your favourite servers.")
        .supportedFamilies([.systemSmall, .systemMedium, .systemLarge])
    }
}
