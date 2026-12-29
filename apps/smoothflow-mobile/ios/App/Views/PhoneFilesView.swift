import PhotosUI
import SwiftUI
import UniformTypeIdentifiers

/// The plus beside a writing line: a photo, a new one, or a file for the agent.
struct AttachButton: View {
    let files: PhoneFiles
    var id = "attach"
    /// Inside a field, which has an edge already.
    var isPlain = false
    @State private var picksPhotos = false
    @State private var picksFiles = false
    @State private var takesPhoto = false
    @State private var photos: [PhotosPickerItem] = []

    var body: some View {
        Menu {
            Button("Photos", systemImage: "photo.on.rectangle") { picksPhotos = true }
            if UIImagePickerController.isSourceTypeAvailable(.camera) {
                Button("Take Photo", systemImage: "camera") { takesPhoto = true }
            }
            Button("Files", systemImage: "folder") { picksFiles = true }
            // Asking what is there reads nothing; iOS asks the person when it is read.
            if UIPasteboard.general.hasImages {
                Button("Paste Picture", systemImage: "doc.on.clipboard", action: paste)
            }
        } label: {
            Image(systemName: "plus")
                .font(.subheadline.weight(.semibold))
                .foregroundStyle(FlowTheme.ink)
                .frame(width: FlowTheme.touchTarget, height: FlowTheme.touchTarget)
                .background(isPlain ? .clear : FlowTheme.surfaceElevated, in: RoundedRectangle(cornerRadius: FlowTheme.Radius.md, style: .continuous))
                .overlay(RoundedRectangle(cornerRadius: FlowTheme.Radius.md, style: .continuous).strokeBorder(isPlain ? .clear : FlowTheme.border, lineWidth: 1))
                .contentShape(Rectangle())
        }
        .accessibilityLabel("Add a photo or file")
        .accessibilityIdentifier(id)
        .photosPicker(isPresented: $picksPhotos, selection: $photos, maxSelectionCount: 10, matching: .images)
        .onChange(of: photos) { _, picked in
            guard !picked.isEmpty else { return }
            photos = []
            Task { await add(picked) }
        }
        .fileImporter(isPresented: $picksFiles, allowedContentTypes: [.item], allowsMultipleSelection: true) { result in
            guard case let .success(urls) = result else { return }
            Task { for url in urls { await files.add(file: url) } }
        }
        .fullScreenCover(isPresented: $takesPhoto) {
            Camera { image in
                takesPhoto = false
                if let data = image?.jpegData(compressionQuality: 0.95) { Task { await files.add(photo: data, name: Self.name("Photo")) } }
            }
            .ignoresSafeArea()
        }
    }

    private func add(_ picked: [PhotosPickerItem]) async {
        for (i, item) in picked.enumerated() {
            let name = Self.name("Photo") + (picked.count > 1 ? "-\(i + 1)" : "")
            if let data = try? await item.loadTransferable(type: Data.self) {
                await files.add(photo: data, name: name)
            } else {
                files.fail(name, "It is not on this phone, and iCloud didn't send it.")
            }
        }
    }

    private func paste() {
        for data in (UIPasteboard.general.images ?? []).compactMap({ $0.pngData() }) {
            Task { await files.add(photo: data, name: Self.name("Picture")) }
        }
    }

    /// An agent may list several of them, so the time is in the name.
    private static func name(_ what: String) -> String {
        what + "-" + Date.now.formatted(.verbatim("\(hour: .twoDigits(clock: .twentyFourHour, hourCycle: .zeroBased)).\(minute: .twoDigits).\(second: .twoDigits)", timeZone: .current, calendar: .current))
    }
}

/// What goes along with the message, above the line it is written in.
struct AttachedRow: View {
    let files: PhoneFiles
    /// From the edges, where the row has none around it.
    var inset = FlowTheme.Space.lg

    var body: some View {
        if !files.items.isEmpty {
            ScrollView(.horizontal, showsIndicators: false) {
                HStack(spacing: FlowTheme.Space.sm) {
                    ForEach(files.items) { chip($0) }
                }
                .padding(.horizontal, inset)
            }
            .padding(.top, FlowTheme.Space.sm)
        }
    }

    private func chip(_ item: PhoneFiles.Item) -> some View {
        HStack(spacing: FlowTheme.Space.sm) {
            Group {
                if let picture = item.picture {
                    Image(uiImage: picture).resizable().scaledToFill()
                } else {
                    Image(systemName: "doc").foregroundStyle(FlowTheme.muted)
                }
            }
            .frame(width: 32, height: 32)
            .background(FlowTheme.fieldGround)
            .clipShape(RoundedRectangle(cornerRadius: FlowTheme.Radius.sm, style: .continuous))
            .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 1) {
                Text(item.name)
                    .font(FlowTheme.TextStyle.caption.weight(.medium))
                    .foregroundStyle(FlowTheme.ink)
                    .lineLimit(1)
                    .truncationMode(.middle)
                status(item)
            }
            .frame(maxWidth: 170, alignment: .leading)
            .accessibilityElement(children: .combine)
            .accessibilityIdentifier("attached.item")
            Button { files.remove(item.id) } label: {
                Image(systemName: "xmark")
                    .font(.caption2.weight(.bold))
                    .foregroundStyle(FlowTheme.muted)
                    .frame(width: 32, height: FlowTheme.touchTarget)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel("Remove \(item.name)")
            .accessibilityIdentifier("attached.remove")
        }
        .padding(.leading, FlowTheme.Space.sm)
        .background(FlowTheme.surfaceElevated, in: RoundedRectangle(cornerRadius: FlowTheme.Radius.md, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: FlowTheme.Radius.md, style: .continuous).strokeBorder(FlowTheme.border, lineWidth: 1))
    }

    @ViewBuilder private func status(_ item: PhoneFiles.Item) -> some View {
        switch item.state {
        case let .sending(part):
            ProgressView(value: part).tint(FlowTheme.ink).frame(width: 90, height: 14)
                .accessibilityLabel("Sending to your Mac")
        case .sent:
            Text("On your Mac").font(FlowTheme.TextStyle.caption).foregroundStyle(FlowTheme.muted)
        case let .failed(why):
            HStack(spacing: FlowTheme.Space.xs) {
                Text(why).lineLimit(2)
                if files.canRetry(item) {
                    Button("Try again") { files.retry(item.id) }.fontWeight(.semibold).underline()
                }
            }
            .font(FlowTheme.TextStyle.caption)
            .foregroundStyle(FlowTheme.danger)
        }
    }
}

private struct Camera: UIViewControllerRepresentable {
    let done: (UIImage?) -> Void

    func makeUIViewController(context: Context) -> UIImagePickerController {
        let camera = UIImagePickerController()
        camera.sourceType = .camera
        camera.delegate = context.coordinator
        return camera
    }

    func updateUIViewController(_: UIImagePickerController, context _: Context) {}
    func makeCoordinator() -> Coordinator { Coordinator(done) }

    final class Coordinator: NSObject, UIImagePickerControllerDelegate, UINavigationControllerDelegate {
        let done: (UIImage?) -> Void
        init(_ done: @escaping (UIImage?) -> Void) { self.done = done }
        func imagePickerController(_: UIImagePickerController, didFinishPickingMediaWithInfo info: [UIImagePickerController.InfoKey: Any]) {
            done(info[.originalImage] as? UIImage)
        }
        func imagePickerControllerDidCancel(_: UIImagePickerController) { done(nil) }
    }
}
