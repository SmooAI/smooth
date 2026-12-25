import SwiftUI
import simd

/// Presence visual tokens for Pearl Space, aligned with `../Sources/UI/Theme.swift`
/// so this folder compiles standalone on both macOS 15 and iOS 18.
///
/// Dark mode is a warm observatory; light mode is its own sunlit ceramic studio —
/// not dark inverted. Colour is spent strictly on state and action: coral for the
/// one primary action, amber strictly for `needsYou` pearls, jade for in-progress
/// pearls, and teal-to-blue left untouched for Big Smooth.
enum Look {
    // MARK: - Spacing & radii

    enum Space {
        static let xxs: CGFloat = 4
        static let xs: CGFloat = 6
        static let sm: CGFloat = 8
        static let md: CGFloat = 12
        static let lg: CGFloat = 16
        static let xl: CGFloat = 24
    }

    enum Radius {
        static let sm: CGFloat = 6
        static let md: CGFloat = 8
        static let lg: CGFloat = 12
        static let xl: CGFloat = 16
    }

    // MARK: - Typography

    enum TextStyle {
        static let title = Font.system(size: 16, weight: .semibold)
        static let cardTitle = Font.system(size: 14, weight: .semibold)
        static let body = Font.system(size: 13)
        static let callout = Font.system(size: 12.5)
        static let label = Font.system(size: 12, weight: .medium)
        static let caption = Font.system(size: 11.5)
        static let micro = Font.system(size: 10.5)
        static let sectionHeader = Font.system(size: 10.5, weight: .semibold)
    }

    // MARK: - Adaptive SwiftUI palette

    struct Palette: Equatable, Sendable {
        let isDark: Bool

        // UI chrome surfaces
        let ground: Color
        let panel: Color
        let surface: Color
        let surfaceElevated: Color
        let fieldGround: Color
        let border: Color
        let borderStrong: Color
        let ink: Color
        let muted: Color
        let faint: Color
        let selection: Color

        // Semantic colours
        let coral: Color
        let coralHover: Color
        let coralWash: Color
        let amber: Color
        let amberWash: Color
        let amberBorder: Color
        let online: Color
        let danger: Color

        // 3D Metal world colours
        let skyTop: SIMD3<Float>
        let skyHorizon: SIMD3<Float>
        let skyBottom: SIMD3<Float>
        let fogColor: SIMD3<Float>

        let pearlNeedsYou: SIMD3<Float>
        let pearlInProgress: SIMD3<Float>
        let pearlOpen: SIMD3<Float>
        let pearlClosed: SIMD3<Float>
        let projectCore: SIMD3<Float>
        let youCore: SIMD3<Float>
        let youGlow: SIMD3<Float>
        let selectionCoral: SIMD3<Float>

        let linkProject: SIMD3<Float>
        let linkActive: SIMD3<Float>
        let linkClosed: SIMD3<Float>
        let linkSelected: SIMD3<Float>
        let linkUrgent: SIMD3<Float>

        /// Dark mode: warm espresso observatory with lustrous jade pearls, soft champagne-silver
        /// open pearls, warm river-stone finished pearls, and a luminous personal hearth at You.
        static let dark = Palette(
            isDark: true,
            ground: Color(red: 0.090, green: 0.082, blue: 0.075),
            panel: Color(red: 0.114, green: 0.102, blue: 0.094).opacity(0.92),
            surface: Color(red: 0.145, green: 0.129, blue: 0.118).opacity(0.94),
            surfaceElevated: Color(red: 0.184, green: 0.165, blue: 0.149),
            fieldGround: Color(red: 0.102, green: 0.090, blue: 0.082),
            border: Color(red: 0.961, green: 0.937, blue: 0.902).opacity(0.11),
            borderStrong: Color(red: 0.961, green: 0.937, blue: 0.902).opacity(0.22),
            ink: Color(red: 0.937, green: 0.918, blue: 0.886),
            muted: Color(red: 0.659, green: 0.624, blue: 0.580),
            faint: Color(red: 0.522, green: 0.486, blue: 0.447),
            selection: Color(red: 0.961, green: 0.937, blue: 0.902).opacity(0.10),
            coral: Color(red: 0.800, green: 0.314, blue: 0.192),
            coralHover: Color(red: 0.859, green: 0.373, blue: 0.251),
            coralWash: Color(red: 0.800, green: 0.314, blue: 0.192).opacity(0.16),
            amber: Color(red: 0.910, green: 0.651, blue: 0.180),
            amberWash: Color(red: 0.910, green: 0.651, blue: 0.180).opacity(0.14),
            amberBorder: Color(red: 0.910, green: 0.651, blue: 0.180).opacity(0.42),
            online: Color(red: 0.243, green: 0.722, blue: 0.518),
            danger: Color(red: 0.878, green: 0.353, blue: 0.353),
            skyTop: SIMD3<Float>(0.068, 0.060, 0.055),
            skyHorizon: SIMD3<Float>(0.122, 0.108, 0.096),
            skyBottom: SIMD3<Float>(0.054, 0.048, 0.044),
            fogColor: SIMD3<Float>(0.102, 0.091, 0.082),
            pearlNeedsYou: SIMD3<Float>(0.95, 0.68, 0.18),
            pearlInProgress: SIMD3<Float>(0.26, 0.80, 0.58),
            pearlOpen: SIMD3<Float>(0.68, 0.63, 0.58),
            pearlClosed: SIMD3<Float>(0.34, 0.30, 0.27),
            projectCore: SIMD3<Float>(0.74, 0.66, 0.56),
            youCore: SIMD3<Float>(0.99, 0.96, 0.90),
            youGlow: SIMD3<Float>(0.96, 0.89, 0.76),
            selectionCoral: SIMD3<Float>(0.88, 0.37, 0.24),
            linkProject: SIMD3<Float>(0.86, 0.78, 0.67),
            linkActive: SIMD3<Float>(0.76, 0.70, 0.62),
            linkClosed: SIMD3<Float>(0.42, 0.38, 0.34),
            linkSelected: SIMD3<Float>(0.90, 0.40, 0.26),
            linkUrgent: SIMD3<Float>(0.92, 0.66, 0.20)
        )

        /// Light mode: sunlit warm-alabaster studio — glazed celadon-jade in-progress pearls,
        /// soft smoky-taupe baroque open pearls, pale warm limestone finished pearls,
        /// and a sculpted dark-bronze compass hearth at You.
        static let light = Palette(
            isDark: false,
            ground: Color(red: 0.961, green: 0.949, blue: 0.925),
            panel: Color(red: 0.980, green: 0.973, blue: 0.957).opacity(0.94),
            surface: Color.white.opacity(0.96),
            surfaceElevated: Color(red: 0.937, green: 0.922, blue: 0.890),
            fieldGround: Color.white,
            border: Color(red: 0.122, green: 0.106, blue: 0.094).opacity(0.11),
            borderStrong: Color(red: 0.122, green: 0.106, blue: 0.094).opacity(0.22),
            ink: Color(red: 0.122, green: 0.106, blue: 0.094),
            muted: Color(red: 0.388, green: 0.357, blue: 0.322),
            faint: Color(red: 0.569, green: 0.529, blue: 0.490),
            selection: Color(red: 0.122, green: 0.106, blue: 0.094).opacity(0.08),
            coral: Color(red: 0.745, green: 0.267, blue: 0.141),
            coralHover: Color(red: 0.667, green: 0.227, blue: 0.110),
            coralWash: Color(red: 0.745, green: 0.267, blue: 0.141).opacity(0.11),
            amber: Color(red: 0.710, green: 0.439, blue: 0.027),
            amberWash: Color(red: 0.996, green: 0.953, blue: 0.839),
            amberBorder: Color(red: 0.788, green: 0.518, blue: 0.059).opacity(0.42),
            online: Color(red: 0.102, green: 0.529, blue: 0.349),
            danger: Color(red: 0.769, green: 0.204, blue: 0.204),
            skyTop: SIMD3<Float>(0.976, 0.965, 0.941),
            skyHorizon: SIMD3<Float>(0.945, 0.929, 0.896),
            skyBottom: SIMD3<Float>(0.902, 0.878, 0.835),
            fogColor: SIMD3<Float>(0.945, 0.929, 0.896),
            pearlNeedsYou: SIMD3<Float>(0.80, 0.49, 0.04),
            pearlInProgress: SIMD3<Float>(0.11, 0.56, 0.38),
            pearlOpen: SIMD3<Float>(0.48, 0.44, 0.40),
            pearlClosed: SIMD3<Float>(0.76, 0.72, 0.67),
            projectCore: SIMD3<Float>(0.34, 0.29, 0.25),
            youCore: SIMD3<Float>(0.15, 0.13, 0.11),
            youGlow: SIMD3<Float>(0.24, 0.20, 0.16),
            selectionCoral: SIMD3<Float>(0.78, 0.27, 0.14),
            linkProject: SIMD3<Float>(0.24, 0.20, 0.17),
            linkActive: SIMD3<Float>(0.34, 0.30, 0.26),
            linkClosed: SIMD3<Float>(0.68, 0.64, 0.58),
            linkSelected: SIMD3<Float>(0.78, 0.27, 0.14),
            linkUrgent: SIMD3<Float>(0.76, 0.47, 0.04)
        )

        static func forScheme(_ scheme: ColorScheme) -> Palette {
            scheme == .dark ? .dark : .light
        }
    }

    static func transition(reduceMotion: Bool) -> Animation? {
        reduceMotion ? nil : .easeOut(duration: 0.16)
    }
}

/// Vector 2D state mark matching the 3D pearl silhouettes:
/// ringed beacon = needs you, full lustrous orb = in progress,
/// quiet parted pearl = open, calm smooth stone = finished.
struct PearlStateGlyph: View {
    let shape: PearlShape
    let palette: Look.Palette
    var size: CGFloat = 12

    var body: some View {
        Group {
            switch shape {
            case .needsYou:
                ZStack {
                    Circle()
                        .strokeBorder(palette.amber.opacity(0.65), lineWidth: 1.2)
                        .frame(width: 10, height: 10)
                    Circle()
                        .fill(palette.amber)
                        .frame(width: 5.5, height: 5.5)
                }
            case .inProgress:
                Circle()
                    .fill(palette.online)
                    .frame(width: 8, height: 8)
            case .open:
                ZStack {
                    Circle()
                        .strokeBorder(palette.muted, lineWidth: 1.5)
                        .frame(width: 7, height: 7)
                    Rectangle()
                        .fill(palette.muted)
                        .frame(width: 5, height: 1.1)
                }
            case .closed:
                Capsule()
                    .fill(palette.faint)
                    .frame(width: 7, height: 4.5)
            }
        }
        .frame(width: size, height: size)
        .accessibilityHidden(true)
    }
}
