# Nod architecture

Nod runs a decision server backed by SQLite, plus clients that present requests
and sign the user's chosen option. A deployment normally has one server process.
The live event bus is process-local; adding server replicas requires a shared
notification mechanism so mutations on one replica reach sockets on another.
The database remains the authority for a decision.

## Components and ownership

| Component | Responsibility | Entry point |
| --- | --- | --- |
| `nod-server` | Authentication, enrollment, request eligibility, transactional decisions, history, push to Apple, admin UI | `server/nod-server/crates/nod-server/src/main.rs` |
| `nod-proto` | Rust wire types, canonical signing formats, verification and protocol vectors | `nod-proto/src/lib.rs` |
| The interface | Everything on screen in the apps. Plain web files that ship inside each app | `client/app/web/app.js` |
| Apple shell | The token, the Secure Enclave keys, Face ID, the live connection, alerts and the badge | `client/nod-apple/Apps/Shared/Shell.swift` |
| `nod-verify` | Offline check of a decision receipt against pinned device keys | `tools/nod-verify/src/main.rs` |

```mermaid
flowchart LR
  Sender[Agent or script] -->|card| Server[nod-server]
  Server --> DB[(SQLite)]
  Server -->|something changed| Shell[Native shell]
  Shell -->|cards, signed answers| Server
  Shell --- Page[Shared interface]
  Server -->|push| Apple[Apple] --> Shell
  Sender -->|checks the answer| Verify[nod-verify]
```

## Request and decision flow

An issuer creates a request with recipients, content, and options. The server
validates and stores the complete request transactionally, then notifies its
eligible recipients. Shared requests resolve on one accepted choice; per-user
requests record each eligible recipient's choice. Client views can project one
user's state without exposing the complete recipient list.

When the server creates a card it writes the whole card once, as one JSON string, and stores it. A device shows what that
string says and signs a digest of exactly those characters, together with the option, the reply, the user, the device, a
nonce and the time. Nobody re-encodes a card, so a client needs no canonical encoder. See [the signing note](signing.md).

Approvals and refusals are signed, notes included. The server refuses an unsigned one, checks a signed one
against the card and the device's registered key, and keeps the verified receipt with the answer. Revoking a device removes
its access and keeps what is needed to check its old receipts.

## The apps

The interface and the shell are separate so that the part that differs per platform stays small. The page never sees the
token or the keys. It asks the shell for data and hands it answers. The shell reads the card's own text to decide whether
an answer is an approval or a refusal, and if so asks for Face ID, Touch ID or the password, naming the card and the answer. The keys
themselves require it, so other software on the device can't use them either.

The interface ships inside the app rather than coming from the server. Otherwise a server could show one card and have you
sign another.

The live connection only says that something changed. The page then asks for the list again, so live updates, reconnecting
and waking up are one path. The last list is kept on the device, so opening the app shows it at once. The server checks a
connection's authorization every fifteen seconds, and every fifteen minutes asks for a refetch in case a message was missed.

A person's attention is finite, so a card can be judged at a glance and its details are a tap away. Red is only for a card
on which a check found something that doesn't add up, never for one that is merely risky. The app does that check itself, in
`check.js`, over the signed text, so neither the sender nor the server can hide a finding. A sender's own warning looks the
same, but is shown as the sender's and after Nod's. A rule that an honest card trips has to go.

Answers are never queued. If the connection drops while one is on its way, the next refetch shows whether it arrived.

The default list has everything waiting plus the latest handled cards. Search asks the server, and can reach any card that
retention has kept.

## Persistence and security boundaries

The server holds request content and recipient/decision evidence. Client-side
signatures establish what a device signed; they do not establish that the
server or issuer is honest. Device and issuer tokens remain bearer credentials.
Use HTTPS when transport confidentiality is needed outside a trusted local
connection.

The Mac and iPhone keep the token and the Secure Enclave key handles in the Keychain, on that device only.

The admin page can add a device, and a device can approve. So it is separate from
the app and holds no app credentials, it shows card titles but never bodies, and it
cannot answer a card. Once a passkey is registered, adding a device needs a fresh
touch or the admin token, not just an open session.

Notification redaction controls previews, not server-side access to request
content. Each device can hide what its alerts say, mute channels, or pause alerts for a while. None of that hides a card in
the app. The server applies these rules to pushes, and the Mac applies them to the alerts it shows itself. APNs
provider acceptance means the provider accepted delivery, not that a person
saw the notification. Durable push job status is distinct from authoritative
request status.

## Tests

`nod-proto` freezes the signing formats with fixed vectors. The app's tests drive the real interface against a real server,
with a stand-in shell that signs with software keys, and check the result with `nod-verify`. The admin page has the same kind
of tests with a virtual Touch ID sensor. CI also compiles both Apple apps. Face ID, Secure Enclave signing, alerts and
pairing by camera need a real device: see [release-checklist.md](release-checklist.md).
