@testable import SmoothFlow
import SwiftUI
import Testing

// SMOODEV-4102: the native spinner keeps the web spinner's geometry and timing.
struct AuroraSpinnerSpecTests {
    @Test func standaloneSizesCarryTheSpectrumAndInlineSizesDoNot() {
        #expect(AuroraSpinnerSpec.defaultTone(diameter: 12) == .current)
        #expect(AuroraSpinnerSpec.defaultTone(diameter: 19.9) == .current)
        #expect(AuroraSpinnerSpec.defaultTone(diameter: 20) == .aurora)
        #expect(AuroraSpinnerSpec.defaultTone(diameter: 40) == .aurora)
    }

    @Test func controlSizesFollowProgressViewAndOnlyRegularUpIsAurora() {
        #expect(AuroraSpinnerSpec.diameter(for: .mini) == 12)
        #expect(AuroraSpinnerSpec.diameter(for: .small) == 16)
        #expect(AuroraSpinnerSpec.diameter(for: .regular) == 20)
        #expect(AuroraSpinnerSpec.diameter(for: .large) == 32)
        #expect(AuroraSpinnerSpec.defaultTone(diameter: AuroraSpinnerSpec.diameter(for: .small)) == .current)
        #expect(AuroraSpinnerSpec.defaultTone(diameter: AuroraSpinnerSpec.diameter(for: .regular)) == .aurora)
    }

    @Test func ringIsTwelvePercentOfTheDiameterButNeverThinnerThanTwoPoints() {
        #expect(AuroraSpinnerSpec.ringWidth(diameter: 40) == 40 * 0.12)
        #expect(AuroraSpinnerSpec.ringWidth(diameter: 12) == 2)
        #expect(AuroraSpinnerSpec.ringWidth(diameter: 16) == 2)
    }

    @Test func cometTurnsOnceASecondClockwise() {
        #expect(AuroraSpinnerSpec.rotationDegrees(elapsed: 0) == 0)
        #expect(abs(AuroraSpinnerSpec.rotationDegrees(elapsed: 0.25) - 90) < 0.0001)
        #expect(abs(AuroraSpinnerSpec.rotationDegrees(elapsed: 10.5) - 180) < 0.0001)
        #expect(abs(AuroraSpinnerSpec.rotationDegrees(elapsed: -0.25) - 270) < 0.0001)
    }

    @Test func reduceMotionRingBreathesFromFullToHalfOverTwoSeconds() {
        #expect(abs(AuroraSpinnerSpec.pulseOpacity(elapsed: 0) - 1) < 0.0001)
        #expect(abs(AuroraSpinnerSpec.pulseOpacity(elapsed: 1) - 0.5) < 0.0001)
        #expect(abs(AuroraSpinnerSpec.pulseOpacity(elapsed: 2) - 1) < 0.0001)
        for step in 0 ... 40 {
            let opacity = AuroraSpinnerSpec.pulseOpacity(elapsed: Double(step) * 0.05)
            #expect(opacity >= 0.5 - 0.0001 && opacity <= 1 + 0.0001)
        }
    }
}
