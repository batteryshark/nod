# The Nod app

One interface for every device, in plain HTML, CSS and JavaScript. It ships inside each app, never from the server, so
a server can't show you one card and have you sign another. A small native shell around it does what the page can't:
[nod-apple](../nod-apple) is the one for iPhone and Mac.

| | |
| --- | --- |
| `web/` | the interface: `app.js`, `markdown.js` (card text to page, never through HTML), `check.js` (what doesn't add up on a card), `app.css` |
| `dev/shell.mjs` | a stand-in shell with software keys, to run the interface in a browser |
| `tests/` | drives it against a real server, and checks the receipt with `nod-verify` |

```sh
node dev/shell.mjs            # then open http://127.0.0.1:8780 (Node 24.8 or later)
```

## What a shell provides

The page calls `nod.call(name, args)`, which returns a promise. A failure is an `Error` whose message can be shown.

| Call | Does |
| --- | --- |
| `start` | Returns `platform` (`ios`, `macos`), `version`, `deviceName`, `alerts` (`on`, `off`, `ask`), on a Mac `login` (whether Nod opens when it starts), and if there are any: `paired.server`, `saved`, `show` (a card to open) and `link` (`server`, `code`) |
| `pair {server, code, name}` | Makes the keys, enrols, keeps the token to itself. Returns `paired` |
| `unpair` | Forgets the token, the keys and the saved cards |
| `api {method, path, body}` | One request to the server. Returns `status` and `body` |
| `answer {id, card, option, text}` | Reads the choice from `card`. If it is an approval or a refusal, asks for Face ID, Touch ID or the password and signs that exact text. Returns `status` and `body`, or `cancelled` |
| `scan` | Phones: opens the camera and returns the `server` and `code` from the admin page's QR code, or nothing |
| `save {text}` | Keeps the cards for the next start |
| `badge {count, body}` | Shows the count, and removes alerts for cards not in `body`, the ids still waiting |
| `login {on}` | Macs: opens Nod when the Mac starts, or stops that. Returns whether it does; without `on` it only looks |
| `copy {text}`, `alerts` | Clipboard, the system's alert settings |
| `open {url}` | Opens a web address in the browser, or an `openchamber://session/` link in OpenChamber. Fails for any other, or if no app opens it |

It calls `nodEvent(name, value)` for `changed`, `resume`, `online` (true or false), `alerts`, `show` (a card id) and `link`.

A shell decides from the card's own text, not from what the page says, whether an answer needs a signature. See
[signing](../../docs/signing.md).
