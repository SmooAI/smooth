import AVFoundation
import SwiftUI
import UIKit

/// Scan the pairing QR from Settings ▸ Phones on your Mac, or paste the
/// `smoothflow://pair?…` link. Asks for camera access only at the moment of scanning.
struct PairSheet: View {
    @Environment(FlowEnvironment.self) private var env
    @Environment(\.scenePhase) private var scenePhase
    let client: FlowClient
    /// A link that arrived before this view (Camera app / deep link).
    var incoming: PairingLink?
    @State private var pasted = ""
    @State private var scanning = false
    @State private var cameraStatus = AVCaptureDevice.authorizationStatus(for: .video)
    @State private var handled: PairingLink?
    /// From outside the app, where any page can open a link: nothing is sent before a yes.
    @State private var asking: PairingLink?
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        ScrollView {
            if let asking { question(asking) } else { page }
        }
        .background(FlowTheme.ground.ignoresSafeArea())
        .navigationTitle("Pair a Mac")
        .navigationBarTitleDisplayMode(.inline)
        .onAppear {
            cameraStatus = AVCaptureDevice.authorizationStatus(for: .video)
            if cameraStatus == .authorized { scanning = true }
            if let incoming, handled != incoming { asking = incoming }
        }
        .onChange(of: scenePhase) { _, phase in
            if phase == .active {
                cameraStatus = AVCaptureDevice.authorizationStatus(for: .video)
                if cameraStatus == .authorized { scanning = true }
            }
        }
    }

    private func question(_ link: PairingLink) -> some View {
        VStack(alignment: .leading, spacing: FlowTheme.Space.lg) {
            Text("Connect to \(link.shownName)?")
                .font(FlowTheme.TextStyle.heroTitle)
                .foregroundStyle(FlowTheme.ink)
                .accessibilityIdentifier("pair.ask")
            // The name is whatever the link says. The address is where it really goes.
            if let host = link.direct?.host() {
                Text(host)
                    .font(FlowTheme.monoBody)
                    .foregroundStyle(FlowTheme.ink)
                    .fixedSize(horizontal: false, vertical: true)
                    .accessibilityIdentifier("pair.ask.host")
            }
            Text("A link opened this. Connect only if it came from your own Mac: this phone will work with that Mac from then on.")
                .font(FlowTheme.TextStyle.callout)
                .foregroundStyle(FlowTheme.muted)
                .fixedSize(horizontal: false, vertical: true)
            Button("Connect") {
                asking = nil
                handled = link
                client.beginPairing(link)
            }
            .buttonStyle(FlowPrimaryButtonStyle(fullWidth: true))
            .accessibilityIdentifier("pair.ask.yes")
            Button("Cancel") {
                handled = link
                dismiss()
            }
            .buttonStyle(FlowSecondaryButtonStyle(fullWidth: true))
            .accessibilityIdentifier("pair.ask.no")
        }
        .padding(FlowTheme.Space.lg)
        .frame(maxWidth: .infinity, alignment: .topLeading)
    }

    private var page: some View {
        VStack(alignment: .leading, spacing: FlowTheme.Space.lg) {
            scanSection
            if client.isPairing {
                FlowSurfaceCard {
                    HStack(spacing: FlowTheme.Space.md) {
                        AuroraSpinner()
                        Text("Waiting for \(client.pendingPairing?.link.label ?? "your Mac")…")
                            .font(FlowTheme.TextStyle.callout)
                            .foregroundStyle(FlowTheme.ink)
                    }
                }
            }
            if let msg = client.pairingMessage {
                let ok = msg.hasPrefix("Paired")
                FlowSurfaceCard {
                    HStack(alignment: .top, spacing: FlowTheme.Space.sm) {
                        Image(systemName: ok ? "checkmark.circle.fill" : "exclamationmark.circle.fill")
                            .foregroundStyle(ok ? FlowTheme.online : FlowTheme.danger)
                        Text(msg)
                            .font(FlowTheme.TextStyle.callout)
                            .foregroundStyle(FlowTheme.ink)
                            .accessibilityIdentifier("pair.message")
                    }
                }
            }
            pasteSection
            pairedMacsSection
        }
        .padding(FlowTheme.Space.lg)
    }

    // MARK: - Scan Section

    private var scanSection: some View {
        VStack(alignment: .leading, spacing: FlowTheme.Space.sm) {
            Text("Scan the code")
                .font(FlowTheme.TextStyle.sectionHeader)
                .foregroundStyle(FlowTheme.muted)
                .textCase(.uppercase)

            FlowSurfaceCard(padding: FlowTheme.Space.md) {
                VStack(alignment: .leading, spacing: FlowTheme.Space.md) {
                    if !QRScannerView.cameraAvailable {
                        Text("No camera on this device — paste the link below, or open it from the Camera app.")
                            .font(FlowTheme.TextStyle.callout)
                            .foregroundStyle(FlowTheme.muted)
                    } else if cameraStatus == .authorized {
                        ZStack(alignment: .bottomLeading) {
                            QRScannerView(active: scanning && !client.isPairing) { text in pair(text) }
                                .frame(height: 240)
                                .clipShape(RoundedRectangle(cornerRadius: FlowTheme.Radius.md, style: .continuous))
                            Text("Point at the code on your Mac")
                                .font(FlowTheme.TextStyle.caption.weight(.medium))
                                .foregroundStyle(.white)
                                .padding(.horizontal, FlowTheme.Space.md)
                                .padding(.vertical, FlowTheme.Space.xs)
                                .background(Color.black.opacity(0.62), in: Capsule())
                                .padding(FlowTheme.Space.sm)
                        }
                    } else if cameraStatus == .denied || cameraStatus == .restricted {
                        VStack(alignment: .leading, spacing: FlowTheme.Space.sm) {
                            Text("Camera access is off.")
                                .font(FlowTheme.TextStyle.cardTitle)
                                .foregroundStyle(FlowTheme.ink)
                            Text("Turn on Camera in Settings to scan your Mac's code, or paste the link below.")
                                .font(FlowTheme.TextStyle.callout)
                                .foregroundStyle(FlowTheme.muted)
                            Button("Open Settings") {
                                if let url = URL(string: UIApplication.openSettingsURLString) {
                                    UIApplication.shared.open(url)
                                }
                            }
                            .buttonStyle(FlowPrimaryButtonStyle(fullWidth: true))
                        }
                    } else {
                        // Camera permission is asked ONLY when the person chooses to scan.
                        VStack(alignment: .leading, spacing: FlowTheme.Space.sm) {
                            Text("Use your camera to scan the code shown on your Mac.")
                                .font(FlowTheme.TextStyle.callout)
                                .foregroundStyle(FlowTheme.muted)
                            Button {
                                Task {
                                    let granted = await AVCaptureDevice.requestAccess(for: .video)
                                    cameraStatus = AVCaptureDevice.authorizationStatus(for: .video)
                                    scanning = granted
                                }
                            } label: {
                                Label("Scan the code", systemImage: "camera.viewfinder")
                            }
                            .buttonStyle(FlowPrimaryButtonStyle(fullWidth: true))
                            .accessibilityIdentifier("pair.camera.open")
                        }
                    }

                    VStack(alignment: .leading, spacing: 2) {
                        Text("On your Mac: Settings, Phones, Pair a phone.")
                            .font(FlowTheme.TextStyle.caption)
                            .foregroundStyle(FlowTheme.muted)
                        Text("Tailscale must be on, on both devices. Everything between you and your Mac is encrypted.")
                            .font(FlowTheme.TextStyle.caption)
                            .foregroundStyle(FlowTheme.faint)
                    }
                }
            }
        }
    }

    // MARK: - Paste Link

    private var pasteSection: some View {
        VStack(alignment: .leading, spacing: FlowTheme.Space.sm) {
            Text("Or paste the link")
                .font(FlowTheme.TextStyle.sectionHeader)
                .foregroundStyle(FlowTheme.muted)
                .textCase(.uppercase)

            FlowSurfaceCard {
                VStack(alignment: .leading, spacing: FlowTheme.Space.md) {
                    TextField("smoothflow://pair?…", text: $pasted)
                        .textInputAutocapitalization(.never)
                        .autocorrectionDisabled()
                        .font(FlowTheme.monoBody)
                        .foregroundStyle(FlowTheme.ink)
                        .padding(FlowTheme.Space.md)
                        .background(FlowTheme.fieldGround, in: RoundedRectangle(cornerRadius: FlowTheme.Radius.sm, style: .continuous))
                        .overlay(RoundedRectangle(cornerRadius: FlowTheme.Radius.sm, style: .continuous).strokeBorder(FlowTheme.borderStrong, lineWidth: 1))
                        .accessibilityIdentifier("pair.link")

                    Button("Pair") { pair(pasted) }
                        .buttonStyle(FlowSecondaryButtonStyle(fullWidth: true))
                        .disabled(!PairingLink.looksLike(pasted) || client.isPairing)
                        .accessibilityIdentifier("pair.submit")
                }
            }
        }
    }

    // MARK: - Paired Macs

    private var pairedMacsSection: some View {
        VStack(alignment: .leading, spacing: FlowTheme.Space.sm) {
            Text("Paired Macs")
                .font(FlowTheme.TextStyle.sectionHeader)
                .foregroundStyle(FlowTheme.muted)
                .textCase(.uppercase)

            FlowSurfaceCard {
                if client.pairings.isEmpty {
                    Text("None yet.")
                        .font(FlowTheme.TextStyle.callout)
                        .foregroundStyle(FlowTheme.muted)
                } else {
                    VStack(spacing: FlowTheme.Space.md) {
                        ForEach(Array(client.pairings.enumerated()), id: \.element.id) { index, p in
                            if index > 0 { FlowHairline() }
                            HStack(spacing: FlowTheme.Space.md) {
                                Image(systemName: "lock.fill")
                                    .foregroundStyle(client.currentPairing?.daemonDevice == p.daemonDevice && client.encrypted ? FlowTheme.online : FlowTheme.faint)
                                VStack(alignment: .leading, spacing: 2) {
                                    Text(p.daemonLabel)
                                        .font(FlowTheme.TextStyle.cardTitle)
                                        .foregroundStyle(FlowTheme.ink)
                                    Text("\(p.daemonDevice) · \(p.pairedAt.formatted(date: .abbreviated, time: .shortened))")
                                        .font(FlowTheme.TextStyle.caption)
                                        .foregroundStyle(FlowTheme.muted)
                                }
                                Spacer()
                                Button("Forget") { client.unpair(p.daemonDevice) }
                                    .buttonStyle(FlowDestructiveButtonStyle())
                            }
                            .accessibilityIdentifier("pair.row.\(p.daemonDevice)")
                        }
                    }
                }
            }
        }
    }

    private func pair(_ text: String) {
        if PhoneApproval.Link.looksLike(text) {
            do { env.pendingApprovalLink = try PhoneApproval.Link(text) } catch { client.pairingMessage = error.localizedDescription }
            return
        }
        do {
            let link = try PairingLink.parse(text)
            guard handled != link || !client.isPairing else { return }
            handled = link
            client.beginPairing(link)
        } catch {
            client.pairingMessage = "That isn't a SmoothFlow pairing link."
        }
    }
}

/// AVFoundation QR scanner. Only starts running when camera permission is already granted.
struct QRScannerView: UIViewControllerRepresentable {
    var active: Bool
    var onCode: (String) -> Void

    static var cameraAvailable: Bool { AVCaptureDevice.default(for: .video) != nil }

    func makeUIViewController(context: Context) -> ScannerController {
        let vc = ScannerController()
        vc.onCode = onCode
        return vc
    }

    func updateUIViewController(_ vc: ScannerController, context: Context) {
        vc.onCode = onCode
        vc.setActive(active)
    }

    final class ScannerController: UIViewController, AVCaptureMetadataOutputObjectsDelegate {
        var onCode: ((String) -> Void)?
        private let session = AVCaptureSession()
        private var preview: AVCaptureVideoPreviewLayer?
        private var configured = false
        private var last: String?

        override func viewDidLoad() {
            super.viewDidLoad()
            view.backgroundColor = .black
            configureSessionIfAuthorized()
        }

        private func configureSessionIfAuthorized() {
            guard !configured, AVCaptureDevice.authorizationStatus(for: .video) == .authorized else { return }
            guard let device = AVCaptureDevice.default(for: .video), let input = try? AVCaptureDeviceInput(device: device) else { return }
            let output = AVCaptureMetadataOutput()
            guard session.canAddInput(input), session.canAddOutput(output) else { return }
            session.addInput(input)
            session.addOutput(output)
            output.setMetadataObjectsDelegate(self, queue: .main)
            output.metadataObjectTypes = [.qr]
            let layer = AVCaptureVideoPreviewLayer(session: session)
            layer.videoGravity = .resizeAspectFill
            layer.frame = view.bounds
            view.layer.addSublayer(layer)
            preview = layer
            configured = true
        }

        override func viewDidLayoutSubviews() {
            super.viewDidLayoutSubviews()
            preview?.frame = view.bounds
        }

        func setActive(_ active: Bool) {
            let session = session
            if active {
                configureSessionIfAuthorized()
                guard configured, !session.isRunning else { return }
                DispatchQueue.global(qos: .userInitiated).async { session.startRunning() }
            } else if session.isRunning {
                DispatchQueue.global(qos: .userInitiated).async { session.stopRunning() }
            }
        }

        nonisolated func metadataOutput(_: AVCaptureMetadataOutput, didOutput objects: [AVMetadataObject], from _: AVCaptureConnection) {
            guard let code = (objects.first as? AVMetadataMachineReadableCodeObject)?.stringValue else { return }
            Task { @MainActor in self.scanned(code) }
        }

        private func scanned(_ code: String) {
            guard code != last else { return }
            last = code
            onCode?(code)
        }
    }
}

extension PairingLink {
    /// The Mac's name as the link gives it, short and without tricks.
    var shownName: String { PhoneApproval.shownName(label, "a Mac") }
}
