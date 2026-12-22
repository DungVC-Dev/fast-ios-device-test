# Sample flows

Flows that drive only Apple's own apps and exercise the device commands of `fastSimulatorTest`.
Each names the Simulator `fast-ios-device-test smoke`.

| Flow | What it shows |
|---|---|
| `maps-location-route.json` | Maps: a point, a `route` that keeps moving, a route with `wait: true`, the `Freeway Drive` scenario |
| `push-notification.json` | A `push` to Messages, its banner over Settings |
| `settings-status-bar-accessibility.json` | Settings: `status_bar` `preset: "clean"`, dark, `set_content_size` `ax-l`, `increase_contrast` |
| `safari-open-url.json` | `open_url` into Safari, the address bar checked |

## Smoke test before a release

From the folder that holds `examples/` (the source clone, or `~/.local/share/fast-ios-device-test`).
It creates the Simulator, runs every flow, then shuts it down and deletes it however the runs end,
and files no evidence on the Desktop:

```bash
(set -e; U=$(xcrun simctl create "fast-ios-device-test smoke" "iPhone 17"); trap 'xcrun simctl shutdown "$U" 2>/dev/null; xcrun simctl delete "$U"' EXIT; xcrun simctl boot "$U"; xcrun simctl bootstatus "$U" -b >/dev/null; for f in examples/flows/*.json; do FAST_EVIDENCE=0 fastSimulatorTest "$PWD/$f" --artifacts-root "${TMPDIR:-/tmp}/fast-smoke" || exit 1; done)
```

Each flow prints `PASS task=smoke-…`; the first FAIL stops the loop. Without an install, use
`bin/fast-ios-device-test fastSimulatorTest` in place of `fastSimulatorTest`. The flows need the
network only for Safari (`https://example.com`).
