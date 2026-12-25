import SwiftUI

/// The Diff tab (th-26f5b9, Client Spec §14): the engine's structured diff as a
/// phone review tool in the warm Presence look (light & dark).
struct DiffTab: View {
    @Environment(\.openURL) private var openURL
    let client: FlowClient
    let sessionId: String
    @State private var openPath: String?

    private var store: FlowStore { client.store }
    private var base: DiffBase { store.diffBase(sessionId) }
    private var diff: DiffPayload? { store.diff(sessionId, base: base) }
    private var isShell: Bool { store.session(sessionId)?.kind == "shell" }

    var body: some View {
        VStack(spacing: FlowTheme.Space.sm) {
            basePicker
            if let notice = store.diffNotices[sessionId] { noticeBanner(notice) }
            if let diff, let openPath, let index = diff.files.firstIndex(where: { $0.path == openPath }) {
                DiffFileView(client: client, sessionId: sessionId, diff: diff, index: index, isShell: isShell, open: { self.openPath = $0 })
            } else {
                fileList
            }
            if !isShell, !store.comments(sessionId).isEmpty { reviewBar }
        }
        .padding(.top, FlowTheme.Space.sm)
        .task(id: base) {
            client.diffAppeared(sessionId: sessionId)
            if diff == nil { client.requestDiff(sessionId: sessionId) }
        }
        .onDisappear { client.diffDisappeared(sessionId: sessionId) }
        .onChange(of: diff?.files.map(\.path) ?? []) { _, paths in
            if let p = openPath, diff != nil, !paths.contains(p) { openPath = nil }
        }
    }

    // MARK: - Base Picker

    private var basePicker: some View {
        HStack(spacing: FlowTheme.Space.xs) {
            ScrollView(.horizontal, showsIndicators: false) {
                HStack(spacing: FlowTheme.Space.xs) {
                    ForEach(DiffBase.allCases) { b in
                        let selected = b == base
                        Button {
                            guard b != base else { return }
                            openPath = nil
                            store.setDiffBase(sessionId, b)
                        } label: {
                            Text(label(for: b))
                                .font(FlowTheme.TextStyle.caption.weight(selected ? .semibold : .medium))
                                .lineLimit(1)
                                .padding(.horizontal, FlowTheme.Space.md)
                                .padding(.vertical, FlowTheme.Space.xs + 1)
                                .foregroundStyle(selected ? FlowTheme.ground : FlowTheme.muted)
                                .background(selected ? FlowTheme.ink : FlowTheme.surfaceElevated, in: Capsule())
                                .overlay(Capsule().strokeBorder(selected ? FlowTheme.ink : FlowTheme.border, lineWidth: 1))
                                .frame(minHeight: FlowTheme.touchTarget)
                                .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                        .accessibilityAddTraits(selected ? .isSelected : [])
                        .accessibilityIdentifier("diff.base.\(b.rawValue)")
                    }
                }
            }
            Button { client.requestDiff(sessionId: sessionId) } label: {
                Image(systemName: "arrow.clockwise")
                    .font(.subheadline)
                    .foregroundStyle(FlowTheme.muted)
                    .frame(width: FlowTheme.touchTarget, height: FlowTheme.touchTarget)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel("Refresh diff")
            .accessibilityIdentifier("diff.refresh")
        }
        .padding(.leading, FlowTheme.Space.lg)
        .padding(.trailing, FlowTheme.Space.sm)
    }

    private func label(for b: DiffBase) -> String {
        let fromLabel = b == .branch ? store.diff(sessionId, base: .branch)?.from.label : nil
        return DiffRules.baseLabel(b, branchRef: fromLabel.flatMap(DiffRules.branchRef(fromLabel:)))
    }

    private func noticeBanner(_ n: DiffNotice) -> some View {
        let shape = RoundedRectangle(cornerRadius: FlowTheme.Radius.md, style: .continuous)
        return HStack(alignment: .center, spacing: FlowTheme.Space.sm) {
            Text(n.text)
                .font(FlowTheme.TextStyle.callout)
                .foregroundStyle(FlowTheme.ink)
                .frame(maxWidth: .infinity, alignment: .leading)
                .accessibilityIdentifier("diff.notice")
            Button { store.setDiffNotice(sessionId, nil) } label: {
                Image(systemName: "xmark")
                    .font(.caption.weight(.semibold))
                    .foregroundStyle(FlowTheme.muted)
                    .frame(width: FlowTheme.touchTarget, height: FlowTheme.touchTarget)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel("Dismiss")
        }
        .padding(.leading, FlowTheme.Space.md)
        .padding(.trailing, FlowTheme.Space.xxs)
        .padding(.vertical, FlowTheme.Space.xxs)
        .background(n.isError ? FlowTheme.dangerWash : FlowTheme.surface, in: shape)
        .overlay(shape.strokeBorder(n.isError ? FlowTheme.dangerBorder : FlowTheme.border, lineWidth: 1))
        .padding(.horizontal, FlowTheme.Space.lg)
    }

    // MARK: - File List

    @ViewBuilder private var fileList: some View {
        if let diff {
            ScrollView {
                LazyVStack(alignment: .leading, spacing: FlowTheme.Space.sm) {
                    if let pr = store.handoffs[sessionId]?.pr, let s = pr.url, let url = URL(string: s) { prCard(pr, url) }
                    summary(diff)
                    ForEach(Array(DiffRules.tree(diff.files.map(\.path)).enumerated()), id: \.offset) { _, row in
                        if let fi = row.file {
                            fileRow(diff.files[fi], depth: row.depth)
                        } else {
                            Text(row.name + "/")
                                .font(FlowTheme.mono)
                                .foregroundStyle(FlowTheme.muted)
                                .padding(.leading, CGFloat(row.depth) * 12)
                                .padding(.top, FlowTheme.Space.xs)
                        }
                    }
                }
                .padding(.horizontal, FlowTheme.Space.lg)
                .padding(.bottom, FlowTheme.Space.lg)
            }
            .refreshable { client.requestDiff(sessionId: sessionId) }
            .accessibilityIdentifier("diff.files")
        } else {
            VStack { AuroraSpinner(); Spacer() }.padding()
        }
    }

    private func prCard(_ pr: FlowHandoff.PullRequest, _ url: URL) -> some View {
        Button { openURL(url) } label: {
            FlowSurfaceCard(padding: FlowTheme.Space.md) {
                HStack(spacing: FlowTheme.Space.sm) {
                    Text("PR #\(pr.number ?? 0)")
                        .font(FlowTheme.TextStyle.cardTitle)
                        .foregroundStyle(FlowTheme.ink)
                    if let ci = pr.ci, !ci.isEmpty {
                        Text(ci)
                            .font(FlowTheme.TextStyle.caption.weight(.medium))
                            .foregroundStyle(ci == "green" ? FlowTheme.online : FlowTheme.danger)
                    }
                    Spacer()
                    Image(systemName: "arrow.up.right.square")
                        .foregroundStyle(FlowTheme.muted)
                }
            }
        }
        .buttonStyle(.plain)
    }

    @ViewBuilder private func summary(_ d: DiffPayload) -> some View {
        VStack(alignment: .leading, spacing: FlowTheme.Space.xxs) {
            HStack(spacing: FlowTheme.Space.sm) {
                Text("\(d.files.count) file\(d.files.count == 1 ? "" : "s")")
                    .font(FlowTheme.TextStyle.caption.weight(.semibold))
                    .foregroundStyle(FlowTheme.ink)
                Text("+\(d.added)")
                    .font(FlowTheme.mono)
                    .foregroundStyle(FlowTheme.addInk)
                Text("−\(d.deleted)")
                    .font(FlowTheme.mono)
                    .foregroundStyle(FlowTheme.delInk)
                if d.turn?.live == true {
                    HStack(spacing: 4) {
                        StateIndicator(kind: .on, size: 9)
                        Text("turn running · live")
                            .font(FlowTheme.TextStyle.caption)
                            .foregroundStyle(FlowTheme.online)
                    }
                    .accessibilityIdentifier("diff.live")
                }
            }
            .accessibilityElement(children: .combine)
            .accessibilityIdentifier("diff.summary")
            if let note = d.note, !note.isEmpty {
                Text(note)
                    .font(FlowTheme.TextStyle.callout)
                    .foregroundStyle(FlowTheme.muted)
                    .accessibilityIdentifier("diff.note")
            }
            if d.truncated {
                Text("\(d.filesOmitted) more file\(d.filesOmitted == 1 ? "" : "s") not shown — the diff is too large to send whole.")
                    .font(FlowTheme.TextStyle.callout)
                    .foregroundStyle(FlowTheme.muted)
                    .accessibilityIdentifier("diff.truncated")
            }
        }
        .padding(.bottom, FlowTheme.Space.xxs)
    }

    private func fileRow(_ f: DiffFile, depth: Int) -> some View {
        let viewed = store.isViewed(sessionId, f)
        let display = DiffRules.display(f, viewed: viewed)
        let comments = store.comments(sessionId).filter { $0.file == f.path }.count
        let shape = RoundedRectangle(cornerRadius: FlowTheme.Radius.sm, style: .continuous)
        return Button { openPath = f.path } label: {
            HStack(spacing: FlowTheme.Space.sm) {
                Text(f.badge)
                    .font(FlowTheme.mono.bold())
                    .foregroundStyle(FlowTheme.badge(f.status))
                    .frame(width: 14)
                VStack(alignment: .leading, spacing: 2) {
                    Text(f.name)
                        .font(FlowTheme.monoBody)
                        .foregroundStyle(display.collapsed ? FlowTheme.muted : FlowTheme.ink)
                        .lineLimit(1)
                    if let why = display.reason, why != "viewed" {
                        Text(DiffRules.noticeText(f, display))
                            .font(FlowTheme.TextStyle.micro)
                            .foregroundStyle(FlowTheme.muted)
                            .lineLimit(1)
                    } else if f.hunksOmitted == "budget" {
                        Text("large · loads on open")
                            .font(FlowTheme.TextStyle.micro)
                            .foregroundStyle(FlowTheme.muted)
                    }
                }
                Spacer(minLength: 4)
                if comments > 0 {
                    Label("\(comments)", systemImage: "text.bubble")
                        .font(FlowTheme.TextStyle.micro)
                        .foregroundStyle(FlowTheme.ink)
                        .labelStyle(.titleAndIcon)
                }
                Text("+\(f.added)").font(FlowTheme.mono).foregroundStyle(FlowTheme.addInk)
                Text("−\(f.deleted)").font(FlowTheme.mono).foregroundStyle(FlowTheme.delInk)
                Image(systemName: viewed ? "checkmark.circle.fill" : "circle")
                    .foregroundStyle(viewed ? FlowTheme.online : FlowTheme.faint)
                    .accessibilityHidden(true)
            }
            .padding(.vertical, FlowTheme.Space.sm + 2)
            .padding(.horizontal, FlowTheme.Space.md)
            .frame(minHeight: FlowTheme.touchTarget)
            .background(FlowTheme.surface, in: shape)
            .overlay(shape.strokeBorder(FlowTheme.border, lineWidth: 1))
            .padding(.leading, CGFloat(depth) * 12)
        }
        .buttonStyle(.plain)
        .accessibilityValue(viewed ? "viewed" : (display.collapsed ? "collapsed" : ""))
        .accessibilityIdentifier("diff.file.\(f.path)")
    }

    // MARK: - Review Bar

    private var reviewBar: some View {
        let comments = store.comments(sessionId)
        return FlowSurfaceCard(padding: FlowTheme.Space.md) {
            VStack(alignment: .leading, spacing: FlowTheme.Space.sm) {
                DisclosureGroup {
                    ForEach(comments) { c in
                        HStack(alignment: .top, spacing: FlowTheme.Space.sm) {
                            VStack(alignment: .leading, spacing: 2) {
                                Text(c.location).font(FlowTheme.mono).foregroundStyle(FlowTheme.muted)
                                Text(c.text).font(FlowTheme.TextStyle.callout).foregroundStyle(FlowTheme.ink)
                            }
                            Spacer()
                            Button { store.removeComment(sessionId, c.id) } label: {
                                Image(systemName: "trash")
                                    .foregroundStyle(FlowTheme.muted)
                                    .frame(width: FlowTheme.touchTarget, height: FlowTheme.touchTarget)
                            }
                            .buttonStyle(.plain)
                            .accessibilityLabel("Delete comment")
                        }
                    }
                } label: {
                    Text("\(comments.count) pending comment\(comments.count == 1 ? "" : "s")")
                        .font(FlowTheme.TextStyle.callout.weight(.medium))
                        .foregroundStyle(FlowTheme.ink)
                        .accessibilityIdentifier("diff.review.pending")
                }
                .tint(FlowTheme.ink)

                Button { client.sendReview(sessionId: sessionId, base: base) } label: {
                    Text("Send review to agent (\(comments.count))")
                }
                .buttonStyle(FlowPrimaryButtonStyle(fullWidth: true))
                .accessibilityIdentifier("diff.review.send")
            }
        }
        .padding(.horizontal, FlowTheme.Space.lg)
        .padding(.bottom, FlowTheme.Space.xs)
    }
}

private struct CommentTarget: Identifiable {
    let id = UUID()
    let file: String
    let hunkId: String?
    let line: Int?
    let side: String
    var title: String { line.map { "\(file):\($0)" } ?? file }
}

private struct DiffFileView: View {
    let client: FlowClient
    let sessionId: String
    let diff: DiffPayload
    let index: Int
    let isShell: Bool
    let open: (String?) -> Void
    @State private var shown: Set<String> = []
    @State private var revert: DiffHunk?
    @State private var commentTarget: CommentTarget?
    @State private var draft = ""

    private var store: FlowStore { client.store }
    private var file: DiffFile { diff.files[index] }
    private var order: [Int] { DiffRules.fileOrder(diff.files.map(\.path)) }
    private var viewed: Bool { store.isViewed(sessionId, file) }

    var body: some View {
        let display = DiffRules.display(file, viewed: viewed)
        let expanded = !display.collapsed || shown.contains(DiffRules.viewedKey(file))
        VStack(spacing: FlowTheme.Space.xs) {
            header
            ScrollView {
                LazyVStack(alignment: .leading, spacing: FlowTheme.Space.md) {
                    fileComments
                    if !expanded {
                        notice(DiffRules.noticeText(file, display), show: true)
                    } else if file.hunksOmitted != nil {
                        HStack(spacing: FlowTheme.Space.sm) {
                            AuroraSpinner()
                            Text("Loading \(file.name)…")
                                .font(FlowTheme.TextStyle.callout)
                                .foregroundStyle(FlowTheme.muted)
                        }
                        .padding(.vertical, FlowTheme.Space.sm)
                        .accessibilityIdentifier("diff.file.loading")
                        .task(id: file.path + diff.base.rawValue) { client.requestDiffPage(sessionId: sessionId, base: diff.base, path: file.path) }
                    } else if file.hunks.isEmpty {
                        notice(DiffRules.noticeText(file, DiffRules.Display(collapsed: true, reason: "no_content", fetch: false)), show: false)
                    } else {
                        ForEach(Array(file.hunks.enumerated()), id: \.element.id) { hi, h in hunk(h, index: hi) }
                        if file.truncated, !file.hunks.contains(where: \.truncated) {
                            notice("File truncated — more changes than the viewer shows", show: false)
                        }
                    }
                }
                .padding(.horizontal, FlowTheme.Space.lg)
                .padding(.bottom, FlowTheme.Space.md)
            }
            .accessibilityIdentifier("diff.file.view")
        }
        // Alert (not confirmationDialog) so Cancel is always visible on iOS 26.
        .alert("Revert this hunk?", isPresented: Binding(get: { revert != nil }, set: { if !$0 { revert = nil } }), presenting: revert) { h in
            Button("Revert hunk", role: .destructive) { client.revertHunk(sessionId: sessionId, base: diff.base, hunkId: h.id) }
            Button("Cancel", role: .cancel) {}
        } message: { _ in
            Text("Undoes these lines in the worktree. Edits made since then make it refuse instead.")
        }
        .sheet(item: $commentTarget) { t in commentSheet(t) }
    }

    // MARK: - Header

    private var header: some View {
        let pos = order.firstIndex(of: index)
        return VStack(alignment: .leading, spacing: FlowTheme.Space.xs) {
            HStack(spacing: FlowTheme.Space.sm) {
                Button { open(nil) } label: {
                    Label("Files", systemImage: "chevron.left")
                        .font(FlowTheme.TextStyle.callout.weight(.medium))
                        .foregroundStyle(FlowTheme.ink)
                        .frame(minHeight: FlowTheme.touchTarget)
                }
                .buttonStyle(.plain)
                .accessibilityIdentifier("diff.files.back")

                Spacer()

                Text(pos.map { "\($0 + 1) of \(order.count)" } ?? "")
                    .font(FlowTheme.TextStyle.caption)
                    .foregroundStyle(FlowTheme.muted)

                Button { step(forward: false) } label: {
                    Image(systemName: "chevron.up")
                        .frame(width: FlowTheme.touchTarget, height: FlowTheme.touchTarget)
                }
                .buttonStyle(.plain)
                .foregroundStyle(FlowTheme.ink)
                .disabled(DiffRules.nextFile(order: order, at: index, forward: false) == nil)
                .accessibilityLabel("Previous file")
                .accessibilityIdentifier("diff.file.previous")

                Button { step(forward: true) } label: {
                    Image(systemName: "chevron.down")
                        .frame(width: FlowTheme.touchTarget, height: FlowTheme.touchTarget)
                }
                .buttonStyle(.plain)
                .foregroundStyle(FlowTheme.ink)
                .disabled(DiffRules.nextFile(order: order, at: index, forward: true) == nil)
                .accessibilityLabel("Next file")
                .accessibilityIdentifier("diff.file.next")
            }

            HStack(alignment: .firstTextBaseline, spacing: FlowTheme.Space.xs) {
                Text(file.badge)
                    .font(FlowTheme.mono.bold())
                    .foregroundStyle(FlowTheme.badge(file.status))
                VStack(alignment: .leading, spacing: 2) {
                    Text(file.path)
                        .font(FlowTheme.mono)
                        .foregroundStyle(FlowTheme.ink)
                        .lineLimit(2)
                        .truncationMode(.head)
                        .accessibilityIdentifier("diff.file.path")
                    if let old = file.oldPath {
                        Text("from \(old)")
                            .font(FlowTheme.TextStyle.micro)
                            .foregroundStyle(FlowTheme.muted)
                    }
                }
                Spacer(minLength: 4)
                Text("+\(file.added)").font(FlowTheme.mono).foregroundStyle(FlowTheme.addInk)
                Text("−\(file.deleted)").font(FlowTheme.mono).foregroundStyle(FlowTheme.delInk)
            }

            HStack(spacing: FlowTheme.Space.sm) {
                Button { markViewed() } label: {
                    Label(viewed ? "Viewed" : "Mark viewed", systemImage: viewed ? "checkmark.circle.fill" : "circle")
                        .font(FlowTheme.TextStyle.caption.weight(.medium))
                        .foregroundStyle(viewed ? FlowTheme.online : FlowTheme.ink)
                        .padding(.horizontal, FlowTheme.Space.md)
                        .frame(minHeight: FlowTheme.touchTarget)
                        .background(FlowTheme.surfaceElevated, in: RoundedRectangle(cornerRadius: FlowTheme.Radius.sm, style: .continuous))
                        .overlay(RoundedRectangle(cornerRadius: FlowTheme.Radius.sm, style: .continuous).strokeBorder(FlowTheme.border, lineWidth: 1))
                }
                .buttonStyle(.plain)
                .accessibilityValue(viewed ? "on" : "off")
                .accessibilityIdentifier("diff.file.viewed")

                if !isShell {
                    Button { commentTarget = CommentTarget(file: file.path, hunkId: nil, line: nil, side: "new") } label: {
                        Label("Comment on file", systemImage: "text.bubble")
                            .font(FlowTheme.TextStyle.caption.weight(.medium))
                            .foregroundStyle(FlowTheme.ink)
                            .padding(.horizontal, FlowTheme.Space.md)
                            .frame(minHeight: FlowTheme.touchTarget)
                            .background(FlowTheme.surfaceElevated, in: RoundedRectangle(cornerRadius: FlowTheme.Radius.sm, style: .continuous))
                            .overlay(RoundedRectangle(cornerRadius: FlowTheme.Radius.sm, style: .continuous).strokeBorder(FlowTheme.border, lineWidth: 1))
                    }
                    .buttonStyle(.plain)
                    .accessibilityIdentifier("diff.file.comment")
                }
            }
        }
        .padding(.horizontal, FlowTheme.Space.lg)
    }

    private func step(forward: Bool) {
        if let next = DiffRules.nextFile(order: order, at: index, forward: forward) { open(diff.files[next].path) }
    }

    private func markViewed() {
        let wasViewed = viewed
        store.toggleViewed(sessionId, file)
        guard !wasViewed else { return }
        if let next = DiffRules.nextFile(order: order, at: index, forward: true) { open(diff.files[next].path) } else { open(nil) }
    }

    // MARK: - Content

    private func notice(_ text: String, show: Bool) -> some View {
        FlowSurfaceCard(padding: FlowTheme.Space.md) {
            HStack {
                Text(text)
                    .font(FlowTheme.TextStyle.callout)
                    .foregroundStyle(FlowTheme.muted)
                    .accessibilityIdentifier("diff.file.notice")
                Spacer()
                if show {
                    Button("Show") { shown.insert(DiffRules.viewedKey(file)) }
                        .buttonStyle(FlowSecondaryButtonStyle())
                        .accessibilityIdentifier("diff.file.show")
                }
            }
        }
    }

    @ViewBuilder private var fileComments: some View {
        ForEach(store.comments(sessionId).filter { $0.file == file.path && $0.range == nil }) { c in commentCard(c) }
    }

    private func hunk(_ h: DiffHunk, index hi: Int) -> some View {
        let shape = RoundedRectangle(cornerRadius: FlowTheme.Radius.md, style: .continuous)
        return VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: FlowTheme.Space.xs) {
                Text(h.header)
                    .font(.system(size: 11, design: .monospaced))
                    .foregroundStyle(DiffPalette.overlay2)
                    .lineLimit(1)
                Spacer(minLength: 4)
                if h.staged {
                    Text("staged")
                        .font(.caption2.bold())
                        .foregroundStyle(DiffPalette.green)
                        .accessibilityIdentifier("diff.hunk.\(h.id).staged")
                }
            }
            .padding(.horizontal, FlowTheme.Space.sm + 2)
            .padding(.vertical, FlowTheme.Space.sm)
            .background(DiffPalette.mantle)

            ForEach(Array(h.lines.enumerated()), id: \.offset) { li, l in
                line(l, hunk: h, hunkIndex: hi, index: li)
                ForEach(store.comments(sessionId).filter { DiffRules.anchors($0, in: file, hunk: hi, line: li) }) { c in
                    commentCard(c)
                        .padding(FlowTheme.Space.sm)
                        .background(DiffPalette.base)
                }
            }

            if h.truncated {
                Text("Hunk truncated — the rest of it is too large to show")
                    .font(.caption2)
                    .foregroundStyle(DiffPalette.overlay2)
                    .padding(FlowTheme.Space.sm)
            }

            hunkActions(h)
        }
        .background(DiffPalette.base)
        .clipShape(shape)
        .overlay(shape.strokeBorder(FlowTheme.border, lineWidth: 1))
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("diff.hunk.\(h.id)")
    }

    private func hunkActions(_ h: DiffHunk) -> some View {
        HStack(spacing: FlowTheme.Space.sm) {
            Button { revert = h } label: {
                Text("Revert")
                    .font(FlowTheme.TextStyle.caption.weight(.medium))
                    .foregroundStyle(DiffPalette.red)
                    .padding(.horizontal, FlowTheme.Space.md)
                    .frame(minHeight: 36)
                    .background(DiffPalette.base, in: RoundedRectangle(cornerRadius: FlowTheme.Radius.sm, style: .continuous))
                    .overlay(RoundedRectangle(cornerRadius: FlowTheme.Radius.sm, style: .continuous).strokeBorder(DiffPalette.red.opacity(0.35), lineWidth: 1))
            }
            .buttonStyle(.plain)
            .accessibilityIdentifier("diff.hunk.\(h.id).revert")

            if diff.base == .uncommitted {
                Button { client.stageHunk(sessionId: sessionId, hunkId: h.id, unstage: h.staged) } label: {
                    Text(h.staged ? "Unstage" : "Stage")
                        .font(FlowTheme.TextStyle.caption.weight(.medium))
                        .foregroundStyle(DiffPalette.text)
                        .padding(.horizontal, FlowTheme.Space.md)
                        .frame(minHeight: 36)
                        .background(DiffPalette.base, in: RoundedRectangle(cornerRadius: FlowTheme.Radius.sm, style: .continuous))
                        .overlay(RoundedRectangle(cornerRadius: FlowTheme.Radius.sm, style: .continuous).strokeBorder(DiffPalette.overlay0.opacity(0.45), lineWidth: 1))
                }
                .buttonStyle(.plain)
                .accessibilityIdentifier("diff.hunk.\(h.id).\(h.staged ? "unstage" : "stage")")
            }
            Spacer()
        }
        .padding(FlowTheme.Space.sm)
        .background(DiffPalette.mantle)
    }

    private func line(_ l: DiffLine, hunk h: DiffHunk, hunkIndex hi: Int, index li: Int) -> some View {
        let sign = switch l.kind {
        case .add: "+"
        case .del: "−"
        case .ctx: " "
        }
        return HStack(alignment: .firstTextBaseline, spacing: 0) {
            Text(l.old.map { "\($0)" } ?? "").frame(width: 30, alignment: .trailing)
            Text(l.new.map { "\($0)" } ?? "").frame(width: 30, alignment: .trailing)
            Text(sign).frame(width: 14)
            Text(DiffStyle.attributed(l, legend: diff.legend)).frame(maxWidth: .infinity, alignment: .leading)
        }
        .font(.system(size: 11.5, design: .monospaced))
        .foregroundStyle(DiffPalette.overlay0)
        .padding(.vertical, 2)
        .padding(.trailing, 6)
        .background(DiffPalette.lineBackground(l.kind))
        .contentShape(Rectangle())
        .onLongPressGesture(minimumDuration: 0.35) {
            guard !isShell, let a = l.anchor else { return }
            commentTarget = CommentTarget(file: file.path, hunkId: h.id, line: a.number, side: a.side)
        }
        .accessibilityElement(children: .combine)
        .accessibilityLabel("\(l.kind == .add ? "added" : l.kind == .del ? "removed" : "context") \(l.new ?? l.old ?? 0): \(l.text)")
        .accessibilityHint(isShell ? "" : "Long-press to comment")
        .accessibilityIdentifier("diff.line.\(h.id).\(li)")
    }

    private func commentCard(_ c: DiffComment) -> some View {
        FlowSurfaceCard(padding: FlowTheme.Space.sm + 2) {
            HStack(alignment: .center, spacing: FlowTheme.Space.sm) {
                Image(systemName: "text.bubble")
                    .foregroundStyle(FlowTheme.muted)
                    .accessibilityHidden(true)
                Text(c.text)
                    .font(FlowTheme.TextStyle.callout)
                    .foregroundStyle(FlowTheme.ink)
                    .frame(maxWidth: .infinity, alignment: .leading)
                Button { store.removeComment(sessionId, c.id) } label: {
                    Image(systemName: "xmark")
                        .font(.caption.weight(.semibold))
                        .foregroundStyle(FlowTheme.muted)
                        .frame(width: FlowTheme.touchTarget, height: FlowTheme.touchTarget)
                }
                .buttonStyle(.plain)
                .accessibilityLabel("Delete comment")
            }
        }
        .accessibilityIdentifier("diff.comment")
    }

    private func commentSheet(_ t: CommentTarget) -> some View {
        NavigationStack {
            VStack(alignment: .leading, spacing: FlowTheme.Space.md) {
                Text(t.title)
                    .font(FlowTheme.mono)
                    .foregroundStyle(FlowTheme.muted)
                TextField("What should the agent change?", text: $draft, axis: .vertical)
                    .lineLimit(3 ... 8)
                    .font(FlowTheme.TextStyle.body)
                    .foregroundStyle(FlowTheme.ink)
                    .padding(FlowTheme.Space.md)
                    .background(FlowTheme.fieldGround, in: RoundedRectangle(cornerRadius: FlowTheme.Radius.md, style: .continuous))
                    .overlay(RoundedRectangle(cornerRadius: FlowTheme.Radius.md, style: .continuous).strokeBorder(FlowTheme.borderStrong, lineWidth: 1))
                    .accessibilityIdentifier("diff.comment.field")
                Text("Comments wait here until you send the review — the agent gets them all as one message.")
                    .font(FlowTheme.TextStyle.caption)
                    .foregroundStyle(FlowTheme.muted)
                Spacer()
            }
            .padding(FlowTheme.Space.lg)
            .background(FlowTheme.ground.ignoresSafeArea())
            .navigationTitle("Comment")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Cancel") { draft = ""; commentTarget = nil }
                        .foregroundStyle(FlowTheme.muted)
                }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Add") {
                        let text = draft.trimmingCharacters(in: .whitespacesAndNewlines)
                        if !text.isEmpty {
                            store.addComment(sessionId, DiffComment(file: t.file, hunkId: t.hunkId, range: t.line.map { $0 ... $0 }, side: t.side, text: text))
                        }
                        draft = ""
                        commentTarget = nil
                    }
                    .fontWeight(.semibold)
                    .foregroundStyle(draft.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ? FlowTheme.faint : FlowTheme.coral)
                    .disabled(draft.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                    .accessibilityIdentifier("diff.comment.add")
                }
            }
        }
        .presentationDetents([.medium])
    }
}

// MARK: - Code Diff Palette

/// Warm ink code surface matching the Mac Presence palette so syntax colours
/// stay crisp and consistent in both light and dark modes.
enum DiffPalette {
    static let base = Color(hex: 0x1A1715)
    static let mantle = Color(hex: 0x231F1C)
    static let overlay0 = Color(hex: 0x857C72)
    static let overlay2 = Color(hex: 0xA89F94)
    static let text = Color(hex: 0xEFEAE2)
    static let green = Color(hex: 0x58C08A)
    static let red = Color(hex: 0xE5686B)
    static let mauve = Color(hex: 0xC98BD0)
    static let peach = Color(hex: 0xE0B25A)
    static let yellow = Color(hex: 0xF0C878)
    static let blue = Color(hex: 0x7C9FF0)
    static let sky = Color(hex: 0x78CFD1)
    static let lavender = Color(hex: 0x9DB8F6)
    static let pink = Color(hex: 0xDBA6E0)
    static let rosewater = Color(hex: 0xF7F3EC)

    static let addLine = green.opacity(0.14)
    static let delLine = red.opacity(0.14)
    static let addWord = green.opacity(0.36)
    static let delWord = red.opacity(0.36)

    static func lineBackground(_ kind: DiffLineKind) -> Color {
        switch kind {
        case .add: addLine
        case .del: delLine
        case .ctx: .clear
        }
    }

    static func color(forToken name: String) -> Color? {
        switch name {
        case "keyword": mauve
        case "string": green
        case "comment", "punctuation": overlay2
        case "number", "constant": peach
        case "function", "tag": blue
        case "type", "attribute": yellow
        case "variable": text
        case "property": lavender
        case "operator": sky
        case "macro", "link": rosewater
        case "escape": pink
        case "heading": red
        default: nil
        }
    }
}

/// One line's text as runs: the engine's syntax and word spans (Unicode
/// scalars) folded into contiguous segments. Pure, so it is unit-tested.
enum DiffStyle {
    struct Run: Equatable {
        var text: String
        var token: String?
        var word: Bool
    }

    static func runs(_ l: DiffLine, legend: [String]) -> [Run] {
        let scalars = Array(l.text.unicodeScalars)
        guard !scalars.isEmpty else { return [] }
        var token = [String?](repeating: nil, count: scalars.count)
        var word = [Bool](repeating: false, count: scalars.count)
        for span in l.syntax where span.count == 3 && legend.indices.contains(span[2]) {
            guard let r = DiffText.clamp(scalars.count, span[0], span[1]) else { continue }
            for i in r { token[i] = legend[span[2]] }
        }
        if l.kind != .ctx {
            for span in l.words where span.count == 2 {
                guard let r = DiffText.clamp(scalars.count, span[0], span[1]) else { continue }
                for i in r { word[i] = true }
            }
        }
        var out: [Run] = []
        var start = 0
        for i in 1 ... scalars.count where i == scalars.count || token[i] != token[start] || word[i] != word[start] {
            var s = String.UnicodeScalarView()
            s.append(contentsOf: scalars[start ..< i])
            out.append(Run(text: String(s), token: token[start], word: word[start]))
            start = i
        }
        return out
    }

    static func attributed(_ l: DiffLine, legend: [String]) -> AttributedString {
        var out = AttributedString()
        for run in runs(l, legend: legend) {
            var a = AttributedString(run.text)
            a.foregroundColor = run.token.flatMap(DiffPalette.color(forToken:)) ?? DiffPalette.text
            if run.word { a.backgroundColor = l.kind == .add ? DiffPalette.addWord : DiffPalette.delWord }
            out += a
        }
        if l.truncated {
            var more = AttributedString(" …")
            more.foregroundColor = DiffPalette.overlay0
            out += more
        }
        if l.noEol {
            var eol = AttributedString(" ⏎̸")
            eol.foregroundColor = DiffPalette.red
            out += eol
        }
        return out
    }
}
