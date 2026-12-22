# Dependencies

Each one is justified on its own. Adding one is a decision, not a reflex.

Today: `serde`, `serde_json`,
`windows`, `windows-numerics`, `alacritty_terminal` for the terminal
grid (writing a VT parser is not the project), `syntect` for the
file viewer's colours (writing grammars is not either),
`webview2-com` for the browser pane (the WebView2 COM bindings, on the
same `windows` version), and `tree-sitter` with one grammar crate per
language (Rust, TypeScript and JavaScript, Python) for the lore's code
index (parsing languages is not the project either, and it finds the
calls a regex outline misses), and in `horadric-memory` `candle-core`,
`candle-nn` and `candle-transformers` with `tokenizers` (its `onig`
feature only) to run the embedding model that finds memory by meaning, and Whisper
for dictation (decided 2026-10-30, no new crate), with `rayon`, which
candle already runs on, named so the embedding gets a small pool of its
own at low priority instead of a thread per core (decided 2026-10-30):
Hugging Face's pure Rust ML crates, no DLL to ship and no service that
must be running, and the tokenizer is the one the models were trained
with (writing either is not the project), and in `horadric-link`, for
the bot's node on the relay, `ring`, `p256`, `rustls`, `webpki-roots`
and `tungstenite`: the AES-GCM, ECDH, TLS and WebSocket that Windows
has built in and Linux does not (writing crypto is not the project
either, decided 2026-11-01).
`serde_json` is a plain dependency there since its relay link reads the
relay's frames. Windows keeps CNG and WinHTTP; the crate is used there only
by a test that holds the two to the same bytes. `p256` has its `ecdsa`
feature too, for the signatures a brother's word carries (decided
2026-10-25), which brings `ecdsa`, `rfc6979`, `sha2` and `signature`.
The same verifier checks a release's signature when the bot's node updates
itself (2026-12-20), so that took no new crate; it unpacks the archive
with the system's `tar`.
Not a crate but vendored: `conpty.dll` and `OpenConsole.exe` from
Microsoft's ConPTY package, the pseudo console that passes `CSI c`
through so OSC 7501 works (see
`crates/horadric-pty/conpty/README.md`). Adding one is a decision, not a reflex.

Features of the `windows` crate are not crates: each only compiles in
bindings to a part of the Windows API that is on every machine, so this
page does not list them. Takeover added to them without adding a crate
(2026-11-26). In `horadric`, fourteen for the engine and its elevated
helper: UI Automation and its values (`Win32_UI_Accessibility`,
`Win32_System_Ole`, `Win32_System_Variant`), a window's picture
(`Win32_Graphics_Gdi`, `Win32_Graphics_Dwm`, `Win32_Graphics_Imaging`,
`Win32_Storage_Xps`, where `PrintWindow` lives, `Win32_UI_HiDpi`), real
clicks and keys (`Win32_UI_Input_KeyboardAndMouse`), the clipboard
(`Win32_System_DataExchange`, `Win32_System_Memory`), and the helper's
pipes and who may open them (`Win32_System_Pipes`, `Win32_System_IO`,
`Win32_Security`). In `horadric-ui`, four for the overlay's light round
the screens (`Win32_Graphics_Direct3D`, `Win32_Graphics_Direct3D11`,
`Win32_Graphics_Dxgi`, `Win32_Graphics_DirectComposition`): it is drawn
once and moved by the compositor, so it costs the UI thread nothing per
frame. The same four draw the Hireling's real stone, a pixel shader
on the cube window's own device (2026-12-15). Its shader is compiled by
`d3dcompiler_47.dll`, which is in every Windows since 8.1, loaded by hand
from System32 rather than linked, so a machine without it still starts
and draws the flat cube; no `windows` feature is added for it.
In `horadric`, four more for reading a window UI Automation is blind to
off its picture with Windows' own OCR (`Media_Ocr`, `Graphics_Imaging`
for the bitmap it takes, `Storage_Streams` for the buffer the bitmap is
made from, `Globalization` for the language it reads in), 2026-12-20.
In `horadric-ui`, one more the same day: `Win32_Media_Audio_Endpoints`,
for `dictate/output.rs`, which reads the default output's peak meter
(`IAudioMeterInformation`) to tell whether the PC sounded under a
sentence the Hireling heard, beside the output's kind (headset or
speakers). And one more for barge in through speakers:
`Win32_Media_DxMediaObjects`, for Windows' Voice Capture DSP
(`CLSID_CWMAudioAEC`, the echo canceller every Windows has) in
`dictate/echo.rs`, used when the microphone's communications stream has
no echo cancelling of its own.

`libc` is used in `horadric` and `horadric-pty` for the Unix side of the pty and process code.

## Parakeet's runtime

`ort` 2.0.0-rc.15 in `horadric-memory`, pinned exactly since it is a
release candidate, without its default features and with `std`,
`directml`, `load-dynamic` and `api-24` (decided 2026-12-15, see step 9
of [skydive](plan/skydive.md)). It runs NVIDIA's Parakeet TDT 0.6B v3
for English dictation, as good as Whisper large and many times faster:
8.6 s of speech in 0.39 s on this desktop's CPU, where Whisper's small
English model takes about 2 s. Candle has no Parakeet, and running one
on the GPU through it needs the CUDA toolkit. `ort` brings `ort-sys`, the bindings, and
`libloading`; `load-dynamic` means nothing is downloaded or linked at
build time. The features and the decoding are written here
(`crates/horadric-memory/src/parakeet/`); only the encoder and the
decoder's one step run in ONNX Runtime.

Not crates but native code it loads: `onnxruntime.dll` 1.24.4 from
Microsoft's `Microsoft.ML.OnnxRuntime.DirectML` NuGet package and
`DirectML.dll` 1.15.4 from `Microsoft.AI.DirectML` (MIT both, about 36
MB together). They sit beside `horadric.exe` and are loaded by full path
(`parakeet::runtime_dir`), DirectML first, never from System32, which may
hold older ones. Without them dictation stays on Whisper. DirectML
runs the encoder on any DirectX 12 GPU, but measured slower than the CPU
so far, so the CPU goes first (`parakeet::PREFERRED` has the numbers). The model
itself (670 MB, eight bit) is fetched on first use and pinned by hash
like Whisper's.

- **Dev builds.** `tools\onnxruntime\fetch.ps1` downloads both packages,
  checks them and the two DLLs by SHA-256, and copies the DLLs into
  `target\debug` and `target\release`. Run it once per clean `target`.
- **Shipped builds.** Not by a build script: one may not download
  (nothing is fetched at build time), and copying from the cache would
  still need the script run once while its rerun rules rebuild the
  binary's crate. So the ship steps run
  `tools\onnxruntime\fetch.ps1 -To target\release` after
  `cargo build --release` (RELEASING.md). The pins are also in
  `EXTRAS` in `crates/horadric-core/src/release.rs`, which the rest
  checks against: `reload` and `install` copy each DLL that sits beside
  the build and matches (`install::place_runtime`), moving an old one
  aside so a rollback puts it back, and skip any that is missing or
  wrong. `release sign` refuses a folder without them, and `latest.json`
  lists them as files beside the binaries under the same signature.
  The updater fetches a DLL only when the install lacks that exact one,
  and goes on without one that fails; an updater from before them
  fetches the binaries by name and reads past them. They are in
  `horadric-x64.zip` and on the GitHub release too.
- **The model.** With the engine on Automatic, the runtime here and
  English spoken, Horadric fetches the model in the background once a
  run (`crates/horadric-ui/src/dictate/ahead.rs`) and dictation moves to
  Parakeet at the next recording after it is verified. Settings shows
  how far it is on the Engine row.

## Phonon, the Hireling's voice

No crate: Phonon runs on the same `ort` and the same two DLLs as
Parakeet, and its tokenizer is read by `tokenizers`, already here for
the embedding model (decided 2026-12-15, see step 9 of
[skydive](plan/skydive.md)). The noise it samples, the stretch for its
speed and the text written out for it are written here
(`crates/horadric-memory/src/phonon/`, `horadric_core::speak_text`).

Not a crate but a model: Gradium's Phonon 31M, English, built on
Kyutai's Pocket TTS and the Mimi codec. Apache 2.0, the weights, the
tokenizer and the voices alike: the model card says so of all three, the
LICENSE file is Apache 2.0's text, and the Mimi decoder
(gradium/phonon-mimi) and the voice catalogue (gradium/phonon-voices)
carry Apache 2.0 too. Its larger siblings (phonon-40m) are CC BY-NC and
are not used. Fetched on first use, about 162 MB, every file pinned by
SHA-256 like Parakeet's (`phonon::GRAPHS`, `phonon::TOKENIZER`):

- `onnx/flow_lm.onnx` and `onnx/mimi_decoder.onnx` from
  onnx-community/phonon-31m-en-ONNX at commit `4f0cda7c`, the export
  whose decoder keeps its state between frames. Later commits there,
  and rasa/phonon-31m-en-onnx, decode without state and ran under four
  times real time on this desktop's CPU.
- `voices/<id>.bin` from the same commit for the eight voices offered,
  the gradium/phonon-voices voices as raw floats.
- `tokenizer.5.0.0.json` from gradium/phonon-31m-en at `0a160415`.

The release carries nothing new: the DLLs already ship for Parakeet,
and without them, or until the model is here, the Hireling speaks with
Windows' voice.

## Smart Turn, the end of a turn

No crate: it runs on Parakeet's `ort` and DLLs, on the CPU. Pipecat's
Smart Turn v3.2 (BSD 2, the repository and the model card both say so)
hears whether the human is done speaking to the Hireling's open
microphone (`horadric_memory::turn`, `dictate/turn.rs`), and
`hireling_hush::sounded` has what that does to the pause. One file of
9 MB, `smart-turn-v3.2-cpu.onnx` from pipecat-ai/smart-turn-v3 at commit
`f766f81d`, pinned by SHA-256 and fetched in the background when the
microphone first opens. Its features are Whisper's as Hugging Face makes
them, written here (`turn/mel.rs`) and held to that reference by a test.
Without the DLLs or the model the words alone set the pause.

## The Forge's artefact runtime

Not crates: JavaScript bundled into `crates/horadric-ui/assets/forge/runtime/`
and served to the browser pane, so the Forge shows Claude's React
artefacts offline (decided 2026-10-30 in [the Forge](plan/the-forge.md), the
one place that plan adds dependencies). Built by `tools/forge-runtime/` with
esbuild (a build tool only, not shipped); versions pinned exactly there.
Sizes are minified bytes in the bundle.

- `react` and `react-dom` 18.3.1 (130 KB): what artefacts are written in. 18,
  not 19, because that is what claude.ai's artefacts run on.
- `sucrase` 3.35.1 (180 KB): compiles JSX and TypeScript in the page. A fifth
  of Babel's size, much faster, and it keeps line numbers so an error points
  at the artefact's own line. esbuild-wasm would be 10 MB.
- `@unocss/runtime`, `@unocss/core`, `@unocss/preset-wind3` 66.12.0 and
  `unocss-preset-animations` 1.3.0 (190 KB together): compiles Tailwind
  classes in the page as the DOM changes. Chosen over Tailwind 4's own
  browser build (290 KB) because Claude writes Tailwind 3 classes and
  preset-wind3 keeps their meanings (`bg-opacity-50`, `shadow`, `rounded`,
  border colours) where Tailwind 4 changed them; the animations preset is
  shadcn's `tailwindcss-animate`. `@unocss/reset` gives Tailwind 3's
  preflight.
- `lucide-react` 1.69.0 (830 KB): the icons artefacts use. All of them, with
  their old names, since any may be imported; the biggest single part.
- `recharts` 3.10.1 (450 KB with its d3 parts): the charts artefacts use.
- `radix-ui` 1.8.1 (190 KB for the parts used, with floating-ui for placing popups): the primitives under
  shadcn/ui's select, dialog, tooltip, tabs, accordion, slider and the
  rest. Real Radix, not light local stand ins, so keyboard, focus and
  `asChild` behave as the artefact expects. The shadcn components
  themselves are copied in as source (shadcn is copied, never installed).
- `class-variance-authority` 0.7.1, `clsx` 2.1.1 and `tailwind-merge` 2.6.1
  (25 KB): what shadcn's components and `cn` are built on, and artefacts
  import them too. tailwind-merge 2, not 3, because 3 speaks Tailwind 4.
- `mermaid` 12.3.0 (3.7 MB, its own `mermaid.js`, loaded only when a diagram
  is drawn): `.mmd` files and mermaid blocks in markdown. Without ELK
  (a further 1.5 MB), with dagre as the layout as claude.ai and GitHub draw.

Total 6 MB, 1.6 MB gzipped, of which mermaid is 3.7 MB.
