# fb-text — throwaway Rust framebuffer/text spike

This is a measurement spike for the M5Stack Cardputer Zero, not a client. It
opens `/dev/fb0` (320×170 RGB565, stride 640), rasterizes one 12 px line with
real advance-width metrics, writes one full 108,800-byte frame, prints the
in-process cold-start time and peak RSS, and exits. It is not part of
`zeroagent` and does not touch `tools/` or the shipped client.

## Build

From this directory:

```sh
rustup target add aarch64-unknown-linux-musl
cargo build --release --target aarch64-unknown-linux-musl
```

The binary is `target/aarch64-unknown-linux-musl/release/fb-spike`. It is
statically linked; the embedded `src/DejaVuSans.ttf` means there is no runtime
font dependency.

## Run

On the Zero:

```sh
./fb-spike            # /dev/fb0
FB_PATH=/tmp/fb0 ./fb-spike
```

It prints `cold_us=... peak_rss_kb=... text_px=...`.

## Measured on the Zero

Measured on `192.168.50.132` (320×170 RGB565, stride 640) by the ticket owner
with the static aarch64-musl binary built from this source (same binary, no
rebuild).

| measure | value |
|---|---|
| binary size | **1,249,432 bytes** (`ELF 64-bit LSB executable, ARM aarch64, statically linked, stripped`) |
| cold start (exec → exit) | **~1.6 ms** steady state; 4.19 ms first run after transfer (page-cache penalty), 1.64 ms and 1.69 ms after |
| peak RSS | **712 KB** (`VmHWM`) |
| render (one full-frame write) | **~1.6 ms** in-process, including font parse, layout and the 108,800-byte write |
| text width | `text_px=77.8` for `hermes · ready` at 12 px, matching PIL's `getlength()` |

Wall-clock for the three cold-start runs: 7.1 ms, 4.4 ms, 4.7 ms (including
fork/exec).

Against the Python baseline measured on the same device:

| | Python `zeroagent` | Rust spike | ratio |
|---|---|---|---|
| cold start | 1.04 s | ~1.6 ms | ~650× |
| peak RSS | 50.4 MB | 712 KB | ~72× |
| binary/apt runtime | 21.9 MB | 1.25 MB | ~18× |
| frame work | 41.9 ms | ~1.6 ms | ~26× |

This measures the framebuffer + text path, not the client: no gateway, no SSH,
no keypad, no event stream. The visual check on the device: `hermes · ready`
renders at 12 px, baseline y=20, x=4, white on black; legible at native size.

## Font

`src/DejaVuSans.ttf` is DejaVu Sans (copyright Bitstream, Inc.; DejaVu changes
are in the public domain), distributed under the Bitstream Vera license. See
`LICENSE-DejaVu.txt`.
