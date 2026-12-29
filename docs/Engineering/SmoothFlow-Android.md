# SmoothFlow for Android

Source: `apps/smoothflow-mobile/android` (Kotlin, Compose, Android 8 and later). It does what
[SmoothFlow for iPhone](SmoothFlow-iOS.md) does, with the same words and the same look. That page
says how the phone connects, where Home's list comes from, and what a folder's page or an agent's
Task tab shows. This one has only what differs, how to build it, and how it is tested.

## Where things are

Package `ai.smoo.smoothflow.app`, in the folders of the iPhone app where there is a twin:

| Folder      | What                                                       | iPhone                               |
| ----------- | ---------------------------------------------------------- | ------------------------------------ |
| `flow/`     | connection, encryption, frames, sessions, finding Macs     | `App/Flow`                           |
| `board/`    | projects, agents, pearls, files for a message              | `App/Board`                          |
| `terminal/` | libghostty-vt through JNI, keys, the grid                  | `App/Terminal`                       |
| `screen/`   | the Mac's screen: handshake, sealed line, decoder, fingers | `App/Screen`, `Guard/Shared`         |
| `guard/`    | the key behind a fingerprint or face, sign-in approvals    | `App/Approvals`, `Guard/Shared`      |
| `pearls/`   | the pearls in 3D                                           | `apps/smoothflow/Sources/PearlSpace` |
| `store/`    | settings and what is kept encrypted                        | Keychain, `UserDefaults`             |
| `ui/`       | the pages; `Theme.kt` is `FlowTheme.swift`                 | `App/Views`                          |

`FlowGraph` (`SmoothFlowApplication.kt`) holds one of each for as long as the app lives. Only the top
page is composed, so what has to outlast opening another page belongs there.

## What differs from the iPhone

- **Keys** are in the Android Keystore. The pairing with a Mac is encrypted with a key that never
  leaves it. The key for the Mac's screen and for sign-ins is a P-256 key in StrongBox, or in the
  phone's secure hardware when there is no StrongBox.
- **A touch opens that key for three seconds.** Android has no public way to tie one key agreement to
  one touch, as the Secure Enclave does. The app always asks before it uses the key and never
  relies on those seconds. Without its screen lock the phone has to be set up again. The app also asks
  Android to drop the key when a finger or face is added; the emulator didn't do that, and it is yet to
  be seen on a real phone. It needs Android 12. On an older phone the display button and the approvals card are not shown.
- **The Mac's screen** is decoded by `MediaCodec`. `Hevc.inOrder` tells the decoder that pictures come
  in order, or some phones hold several back.
- **Files that were opened or attached** are copies in the app's cache, wiped later. HTML files open
  without scripts and without the network, laid out as wide as the phone.
- **The QR code** is read by Google's code scanner, so the app needs no camera permission. A phone
  without Google's services can still find the Mac in the list, or take the link.
- **The pearls** are drawn with OpenGL ES 3.0, two points for each dp. Without it the Pearls button is
  not there. A picture that stands still draws nothing.
- **Dark mode and larger text** don't rebuild the activity; Compose follows them.
- **Notifications** that an agent needs you come only while the app is connected to the Mac. Android
  ends that connection some time after you leave the app, and nothing wakes it then.

## Running it

It needs the Android SDK (`ANDROID_HOME`), JDK 17 and, for the UI tests, an emulator.

```bash
cd apps/smoothflow-mobile
npm ci && node mock/server.mjs                # ws://localhost:8787/ws
cd android
scripts/build-ghostty-vt.sh                   # once; downloads the pinned Zig, NDK and Ghostty
./gradlew :app:installDebug
```

Without `build-ghostty-vt.sh` the app builds too, but its terminals show a text copy of the
screen. `ghostty-vt.lock` has to name the same Ghostty as the other apps. In the app: Connect,
Developer, **Use mock server**. The emulator reaches this computer at `10.0.2.2`.

## Tests

```bash
./gradlew :app:testDebugUnitTest              # no phone needed
./gradlew :app:connectedDebugAndroidTest      # the mock has to run
```

- **Unit tests** replay `spec/vectors/*.json` and the daemon's `flow-e2e-v1.json`, as the other apps do.
- **Held to the Mac's own code.** `guard-vectors.json` and `space-vectors.json` were written by the
  Swift sources in `Guard/Shared` and `PearlSpace`. After a change there, write them again: the
  commands are at the top of `scripts/GuardVectors.swift` and `scripts/SpaceVectors.swift`. A test
  that fails then shows what Android has to follow.
- **UI tests** tap through the app against the mock, which has its own code for the screen and the
  vault. They use a pretend key instead of a finger.

Arguments, each as `-Pandroid.testInstrumentationRunnerArguments.<name>=<value>`:

| Name          | What it does                                                                                                   |
| ------------- | -------------------------------------------------------------------------------------------------------------- |
| `mockUrl`     | another mock than `ws://10.0.2.2:8787/ws`                                                                      |
| `dark`        | the tests in dark mode                                                                                         |
| `screenshots` | `true` takes a picture of every page, light and dark (`ScreenshotTest`)                                        |
| `pairLink`    | pairs with whoever made that link: the mock prints one when it starts, `th flow pair --json` makes a real one. |
| `finger`      | uses the real key; needs a finger enrolled, and somebody to touch (`adb emu finger touch 1`)                   |

Pictures land in the app's external folder, `screenshots/`. `smoothflow-android.yml` runs the unit and
UI tests on every pull request that touches the app, the mock or the shared data.

## Releasing

Not set up. `./gradlew :app:assembleRelease` makes an unsigned app; there is no signing key, no store
listing and no workflow for it.

## Not there yet

- Notifications while the app is closed.
- A release.
