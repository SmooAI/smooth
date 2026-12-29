# ADR-022: The Mac's screen on the phone

#decision

**Date**: 2026-12
**Status**: Accepted
**Extends**: [[ADR-021-vault-yes-from-the-phone]]

---

## Context

Away from the Mac, you sometimes need to see more than an agent's terminal: a window, a dialog, what an app is doing. A big screen squeezed onto a phone can't be read, so a useful view goes where the pointer goes. The way to the Mac is there already, over Tailscale and through the daemon. But every agent can reach the daemon, and a screen shows everything.

## Decision

**Our own viewer, from SmoothFlow Guard to the phone, sealed between the two.** The daemon only carries it.

1. **SmoothFlow Guard captures.** It alone holds Screen Recording ([[../Engineering/Computer-Use]]), so no agent inherits it.
2. **A connection of its own.** `flow.board` with `ask: "screen"` gives a paired phone a ticket, good once and for 30 seconds. With it the phone opens a second WebSocket at `/api/flow/phone`, which the daemon joins to `~/.smooth/computer/screen.sock`. Pictures don't hold up the terminals.
3. **Compared once, a face every time.** The phone commits to its keys, the Guard answers with its own, signed, then the phone shows them. Both display six digits made from all of it. Somebody in between has one try in a million, because nobody can pick keys after seeing the other's. Once allowed, each keeps the other's key. The question stays for five minutes even when the phone's app is left, since the person may reach the Mac only through another app on it; the phone keeps its key from when the digits show, and the yes is for that key. The phone's lies in its Secure Enclave and needs a face for every connection.
4. **The part in view, sharp.** The phone says which part it looks at and the Guard encodes just that, plus a margin, at the phone's own resolution. HEVC in hardware, low latency. At most four pictures are on their way; after that the Mac drops frames instead of queuing them.
5. **The pointer is sent by itself**, not in the picture. The phone draws it and glides after it at its own frame rate. It rests while the pointer stays in the middle of the view.

The Mac shows who is watching, with Stop, the whole time. Locking the Mac ends it.

## What it does not stop

- A hostile program running as you can ask to be allowed under any name. The digits won't match your phone's, so say no to a question you didn't cause.
- Whoever holds the unlocked phone and passes its Face ID sees the screen.

## Consequences

- The Mac has to be awake and unlocked, and SmoothFlow open.
- `apps/smoothflow/Guard/Shared/ScreenLink.swift` is compiled into both apps. `apps/smoothflow-mobile/mock/board/screen.mjs` is a second implementation on purpose, and the UI test runs one against the other.

## Alternatives considered

- **VNC (macOS Screen Sharing).** Another password and an open port, no pointer to follow, and it sends the whole screen at any size.
- **WebRTC.** Its strengths, finding a way through firewalls and riding out packet loss, are what Tailscale gives us or a local network doesn't need. It is a large dependency.
- **Through the existing phone connection.** That one ends in the daemon, and one large picture would hold up every key typed.

## Related

- [[ADR-021-vault-yes-from-the-phone]]
- [[../Engineering/Computer-Use]]
- [[../Engineering/SmoothFlow-iOS]]
- [[../Engineering/SmoothFlow-Android]]

## After the first real try (0.2.23)

- The question about a phone shows in the middle of the display with the pointer. In the corner of a 4K display it was missed.
- The Mac checks that the screen can be seen before it asks. The phone keeps its key once it hears the displays, so a yes while the permission was off was asked for again every time.
- A question whose phone hung up goes away, and the same phone asking again replaces its own.
- Settings ▸ Phones on the Mac lists the phones that may see the screen, each with Forget.

## Control (0.2.28, SMOODEV-4335)

- **Allowed once for both.** A phone that may see the screen may also use the Mac. The key in its Secure Enclave and the face for every connection are the same, and a second question would come up on a Mac nobody is at. The question now says "see and control". Without Use Mac apps for the Guard, nothing the phone sends does anything, and the phone says so.
- **The phone knows the pointer first.** It moves its own arrow at once and sends where it is, not how far it went, so nothing drifts. What the Mac reports counts again shortly after the finger rests.
- **All displays are one more display**, number 0: the Guard puts them together before encoding, only the part in view. An older phone app shows it like any other.
- **No typing to a stranger.** On a first connection the phone refuses a Mac that skips the comparison. Somebody in between who does ask can still show a fake screen to a person who never looks at the real one.
- A held button is let go when the phone leaves.

## Watching agents (SMOODEV-4324)

An agent uses the Mac's apps in the background ([[../Engineering/Computer-Use]]). From the phone you see what it does, answer its question, stop it or take over.

- **Only over the sealed line.** Agents can reach the daemon and `app.sock`. So answers, Stop, Take over and Hand back exist only on this line, which needs the allowed phone and a face. The daemon may read who uses which app, by name, for the phone's Home.
- **The agent's own window.** Agents work in windows that others may cover, so the phone gets a picture of that window alone, as one more display with the number 4294967295 (`UInt32.max`). It takes no input there, because a click would land on what covers it.
- **Taking over holds every agent.** Their calls wait up to 45 seconds, then fail. After the hand back an agent may read at once, but has to take a new snapshot before it clicks or types.
- **No agent goes on by itself.** When the phone that took over has said nothing for ten minutes, or the Mac is locked, that counts as Stop, and every permission given to agents ends with it.

### What is said

JSON as Swift writes it, sealed like everything else here. Points and sizes are `[x, y]`, an id is an uppercase UUID.

Both sides give up on a word they don't know. So the Mac first says that it knows these, with `tellsAgents: true` on each display, which older phones skip. The phone then says `agents`, and only after that does the Mac send any. To a Mac without `tellsAgents` the phone sends none of this.

| From the phone                              | Meaning                                                                                                                                                                            |
| ------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `{"agents":{}}`                             | Tell me about agents. Say it again about every 20 seconds: it shows that the phone is still there.                                                                                 |
| `{"answer":{"question":"…","with":"once"}}` | `once` (an hour), `always` (until SmoothFlow quits) or `no`. Does nothing when another question shows by now, nor does `always` for a sensitive app, where it must not be offered. |
| `{"stopAgents":{}}`                         | Stop, as on the Mac.                                                                                                                                                               |
| `{"takeOver":{}}`, `{"handBack":{}}`        | Take over, and give it back.                                                                                                                                                       |

The Mac answers with the whole state whenever something changes:

```json
{
    "agents": {
        "_0": {
            "work": { "agent": "ivy", "app": "Notes" },
            "question": { "id": "0D3C4C3C-…", "agent": "bob", "app": "Mail", "isSensitive": true },
            "isHeld": false,
            "window": { "id": 4294967295, "name": "Notes", "size": [800, 600], "scale": 2, "origin": [10, 20], "takesInput": false }
        }
    }
}
```

`work`, `question` and `window` are left out when there is none; `isHeld` is always there. `origin` is where the window lies among the displays, as with any display. To watch, the phone looks at `window.id` like at a display. When `isHeld` turns true, a phone that asked for it or was watching goes to the display with the middle of the window.
