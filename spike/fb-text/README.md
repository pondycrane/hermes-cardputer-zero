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

Measured on `192.168.50.132` (320×170 RGB565, stride 640) by the worker with the
static aarch64-musl binary built from this source. The binary was copied to the
Zero; `zeroagent` was stopped for the measurement and restarted afterwards.

| measure | value |
|---|---|
| binary size | **1,249,432 bytes** (`ELF 64-bit LSB executable, ARM aarch64, statically linked, stripped`) |
| cold start (exec → exit) | **3.93 ms** steady-state median over 5 runs (3.88–4.05 ms); 5.63 ms first run after transfer (page-cache penalty) |
| in-process cold path | **1.55 ms** steady-state median (1.53–1.57 ms); 2.55 ms first run; includes font parse, layout and the 108,800-byte write |
| peak RSS | **716 KB** max (`VmHWM`; 712–716 KB across 5 runs) |
| text width | `text_px=77.8` for `hermes · ready` at 12 px, matching PIL's `getlength()` |
| panel capture | `zremote cap`; the captured frame is pixel-identical to the same program's frame on the build host; ink bbox x=4..81, y=12..22 (78×11 px); legible at native size |

Against the Python baseline measured on the same device:

| | Python `zeroagent` | Rust spike | ratio |
|---|---|---|---|
| cold start (exec → exit) | 1.04 s | 3.93 ms | ~265× |
| peak RSS | 50.4 MB | 716 KB | ~72× |
| binary/apt runtime | 21.9 MB | 1.25 MB | ~18× |
| frame work | 41.9 ms | ~1.55 ms | ~27× |

This measures the framebuffer + text path, not the client: no gateway, no SSH,
no keypad, no event stream. The visual check on the device: `hermes · ready`
renders at 12 px, baseline y=20, x=4, white on black; the ticket owner confirmed
it is legible at native size.

## Font

`src/DejaVuSans.ttf` is DejaVu Sans (copyright Bitstream, Inc.; DejaVu changes
are in the public domain), distributed under the Bitstream Vera license. See
`LICENSE-DejaVu.txt`.
