# gamebient-input

The Gamebient control canon for Bevy 0.18 games, plus the web glue that makes a game playable on phones, arcade cabinets, docks and TVs without any code of its own.

```rust
use bevy::prelude::*;
use gamebient_input::prelude::*;

#[derive(States, Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
enum GameState { #[default] Menu, Playing, GameOver }

fn main() {
    App::new()
        .add_plugins(DefaultPlugins)
        .init_state::<GameState>()
        .add_plugins(GxInputPlugin::named("My Game"))
        .add_plugins(StateEvents::<GameState>::default())
        .run();
}

fn jump(input: Res<GameInput>) {
    if input.primary_just_pressed { /* A pressed on keyboard, pad, touch or host */ }
}
```

## What you get

- **`GameInput`**, one resource populated every frame in `PreUpdate` from the keyboard, every gamepad, and the virtual source (touch overlay, host relay, Gamepad API). Gameplay reads only this.
- **The canon bindings**, in one tested place: arrows + WASD / D-pad / left stick to move; Z or Space, South or North for A; X or Shift, West or East for B; Enter or pad Start to confirm; Escape or gamepad Start to pause.
- **Frame-coherent edges** computed on the union of sources, with a latch so a tap shorter than a frame still registers and a button is only "released" when no device holds it.
- **On wasm**, via `js/gx.js` shipped by wasm-bindgen as a snippet:
  - the ColecoVision GX **host protocol** (`gx:hello`, `gx:input`, `gx:event`, `gx:set`, `gx:custom`), see [`docs/host-protocol.md`](docs/host-protocol.md);
  - the legacy **`keyEvent` bridge**, replayed as synthetic keyboard events exactly as before;
  - a **Gamepad API** poller with the standard mapping, so pads work in the browser without a parent page;
  - a **Presentation API** receiver for the TV cast path;
  - a **DOM touch overlay** (D-pad, A, B, Start, Select, Pause) shown on touch devices unless the host says it draws its own pad. Its taps are real user activation inside the game document, so audio unlocks.
- **`StateEvents::<S>`** posts a `state` event to the host on every transition, and the plugin posts `ready` at startup. Write `HostEvent::Started`, `HostEvent::GameOver`, `HostEvent::Score(n)` and `HostEvent::Paused(b)` from your systems for the rest.
- **`HostCommand`** messages (`Pause`, `Resume`, `Mute(bool)`, `Hello`, `Seed`, `Custom { name, data }`) arrive when a host sends `gx:set` / `gx:hello` / `gx:custom`; handle the ones that make sense for your game:

```rust
fn apply_host_commands(mut cmds: MessageReader<HostCommand>, mut paused: ResMut<Paused>) {
    for c in cmds.read() {
        match c {
            HostCommand::Pause => paused.0 = true,
            HostCommand::Resume => paused.0 = false,
            HostCommand::Mute(m) => { /* GlobalVolume + AudioSinkPlayback::mute on live sinks */ }
            HostCommand::Hello { .. } => {}
        }
    }
}
```

## Two or more players at once

The canon is one player: every key, pad and touch button drives the same
`GameInput`. For couch co-op or versus, split the devices with
`PlayerSplit` and read each player's input:

```rust
// Title screen: the players picked 2P.
fn start_2p(mut split: ResMut<PlayerSplit>) {
    split.players = 2;
}

// FixedUpdate sim: one TickInput per player.
fn move_players(ticks: Res<TickPlayers>) {
    let p1 = ticks.get(0);
    let p2 = ticks.get(1);
    if p2.primary_just_pressed { /* player 2 pressed A */ }
}
```

- Split, the keyboard is halved (P1: WASD + Space / Z / F for A, Left Shift / X / G for B, plus Enter and Escape; P2: arrows + Period / Right Ctrl / Numpad 0 for A, Slash / Right Shift / Numpad . for B), gamepad *n* is player *n*, the touch overlay is player 1, and a host's `gx:input` with `"player": n` is player *n*.
- `PlayerInputs` is the per-frame view (menus: "P2 press A to join"); `TickPlayers` the per-tick view, built from `PlayerAccumulators` exactly as `TickInput` is built from `InputAccumulator`, so a replay that records each player's held / latched / axis and writes them back into `PlayerAccumulators` in `TickInputSet::Feed` reproduces every edge. A game that skips ticks restores `PlayerTickFrames` as it restores `TickFrame`.
- Unsplit (`players: 1`, the default), player 1 is the canon union bit for bit, so `TickPlayers::get(0)` is always safe to read.
- Set `GxConfig::players` to the most players the game supports; `gx:hello` reports it so hosts know they may address player 2.
- The canon union is unchanged by a split: it still answers every canon key and every pad (pause and menus keep working from any controller).

## Canvas policy

The plugin reads your `Window` and records a `CanvasPolicy`:

- `fit_canvas_to_parent: false` → **pinned**. The backbuffer stays at the configured physical size on every display. On wasm the glue sizes the canvas box to `physical / devicePixelRatio` and letterboxes it with a CSS transform, so a 960×720 game shades 0.69 MP on a 4K TV *and* on a DPR 3 phone. Build the matching `Window` from one of the sanctioned sizes and spread your own fields over it:

  | Constant | Size | Aspect |
  |---|---|---|
  | `CanvasPolicy::PINNED_4X3` | 960×720 | 4:3 |
  | `CanvasPolicy::PINNED_1X1` | 720×720 | 1:1 |
  | `CanvasPolicy::PINNED_3X4` | 720×960 | 3:4 |
  | `CanvasPolicy::PINNED_720P` | 1280×720 | 16:9 (legacy) |

  `gx:hello` reports the aspect derived from the pinned size; set `GxConfig::aspect` only to override it. Fit-to-parent games report "16:9".
- `fit_canvas_to_parent: true` → **fit**. The canvas tracks its parent at device resolution; the glue does nothing.

Add `GxInputPlugin` after `DefaultPlugins`. The pinned size is read from your `Window` when the plugin is built, before the browser has resized anything; a plugin added earlier falls back to reading the live window at startup, which on a high-DPI display can already report the size multiplied by the device pixel ratio.

`WindowResolution::with_scale_factor_override` never reduces the number of pixels rendered, on web or native. It only changes the logical size. Do not use it as a render scale.

Your loader needs only `<div id="game-container"><canvas id="game"></canvas></div>`; the glue owns the sizing after `init()`. The canvas must sit inside a dedicated container element (the template's `#game-container`); a canvas directly under `<body>` is not centred.

On a portrait phone the touch pad occupies the bottom 190 CSS px. Any canvas that would reach into that strip when centred is aligned to the top and fitted above it. On a full-height phone (390x844) that is 3:4 and taller; on a short portrait viewport (for example 375x548, Safari with toolbars) it includes 16:9, 4:3 and 1:1 as well. Canvases that stay clear of the strip remain centred. In landscape nothing is reserved.

## Using it in a game

```toml
[dependencies]
gamebient-input = { git = "https://github.com/Bread-Heads-Studios/gamebient-input", tag = "v0.4.0" }
```

The crate depends on `bevy` with `default-features = false` and only the features it needs (`bevy_state`, `bevy_window`, `keyboard`, `gamepad`, `std`); your game's own feature list drives everything else. On wasm it also needs `wasm-bindgen` at the exact version of your `wasm-bindgen-cli`.

Your `index.html` no longer needs a `message` listener or Presentation code. Keep the click-to-start gate; if a host may drive the game before the engine starts, expose your unlock as `window.__gxUnlock` so the host's first press can trigger it (see the template).

## Conformance harness

`harness/index.html` frames any game URL, exchanges hellos, drives `gx:input` and legacy `keyEvent`, sends `gx:set`, and ticks off the events it sees. Serve it over HTTP (any static server) so origins are real:

```bash
python3 -m http.server 8082 --directory harness
```

`harness/conformance.mjs` automates the same checks in headless Chrome (software WebGL) and exits non-zero on failure. Run it from a game repo after `build_web.sh`:

```bash
GAME_DIST=dist PLAYING_STATE=Playing node ../gamebient-input/harness/conformance.mjs
```

Add `EXPECT_BACKBUFFER=<width>x<height>` (the game's pinned size, e.g. `960x720`) to also assert the pinned backbuffer under a real device scale factor (`DEVICE_SCALE_FACTOR`, default 2), and that the canvas was letterboxed to the expected rendered (CSS) box in the viewport — not just that `canvas.width`/`height` happen to match (the HTML default is 300×150, and the pre-`gxPinCanvas` size is the configured pinned size, so a naive width check can pass before the glue ever runs). Emulated DPR cannot test this; the harness relaunches Chrome with `--force-device-scale-factor`.

It serves `dist/` and the harness on local ports (`GAME_PORT`, `HARNESS_PORT`, `CHROME_PORT` to change), drives the game to `PLAYING_STATE` with alternating `gx:input` and legacy `keyEvent` presses, then checks the touch overlay under touch emulation. Presses are spaced 3 s apart because Bevy clamps the frame delta under software rendering and the template's screen fades gate input.

## Development

```bash
cargo test                                   # unit tests + doctest
cargo clippy --all-targets -- -D warnings
cargo check --target wasm32-unknown-unknown  # compiles the web glue
node --test js/gx.test.mjs                              # web glue unit tests
node harness/fit.mjs                         # pad never covers the canvas (headless Chrome)
```
