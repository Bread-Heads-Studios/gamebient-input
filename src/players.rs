//! Simultaneous multi-player input: the devices split between players.
//!
//! The canon ([`GameInput`] / [`TickInput`]) is one player: every source is
//! unioned, so any keyboard key, any gamepad and the touch overlay drive
//! the same farter. That stays exactly as it was. A game that wants two (or
//! up to [`MAX_PLAYERS`]) people playing at once sets [`PlayerSplit`] and
//! reads [`PlayerInputs`] (per frame) or [`TickPlayers`] (per fixed tick)
//! instead. With `PlayerSplit { players: 1 }`, the default, player 1 *is*
//! the canon union and the other slots are empty, so a game can always
//! read slot 0.
//!
//! # Which device is which player (split, `players >= 2`)
//!
//! | Source | Player |
//! |---|---|
//! | Keyboard left half: WASD move, Space / Z / F = A, Left Shift / X / G = B, Enter = Start, Escape = Pause | 1 |
//! | Keyboard right half: arrows move, Period / Right Ctrl / Numpad 0 = A, Slash / Right Shift / Numpad . = B | 2 |
//! | Gamepad *n* (in connection order, by entity) | *n* (pads past `players` are ignored here; they still drive the union) |
//! | [`VirtualPlayers`] slot *n* (the host's `gx:input` with `"player": n`, browser pad *n*; touch overlay = 1) | *n* |
//! | [`VirtualInput`] (when no source fills [`VirtualPlayers`]) | 1 |
//!
//! # Replays
//!
//! [`TickPlayers`] is built only from [`PlayerAccumulators`], one per
//! player, exactly as [`TickInput`] is built from the union's
//! `InputAccumulator`. A replay feeder writes the recorded per-player
//! held / latched / axis into `PlayerAccumulators` in
//! [`TickInputSet::Feed`](crate::TickInputSet), and the tick path derives
//! the same edges and the same quantized sticks the live run saw. A game
//! that skips sim ticks restores [`PlayerTickFrames`] like
//! [`TickFrame`](crate::input::TickFrame).

use bevy::prelude::*;

use crate::buttons::{Buttons, edges};
use crate::input::{
    GameInput, InputAccumulator, TickInput, VirtualInput, apply_deadzone, dequantize_axis, derive,
    map_gamepad, map_keys, quantize_axis,
};

/// The most players the split supports.
pub const MAX_PLAYERS: usize = 4;

/// How many players share the devices. Set it when the game's mode is
/// chosen (a title-screen 1P / 2P pick); it takes effect on the next frame.
/// `1` (the default) means no split: player 1 is the canon union.
#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlayerSplit {
    pub players: u8,
}

impl Default for PlayerSplit {
    fn default() -> Self {
        Self { players: 1 }
    }
}

impl PlayerSplit {
    /// Players, clamped to `1..=MAX_PLAYERS`.
    pub fn count(self) -> usize {
        usize::from(self.players).clamp(1, MAX_PLAYERS)
    }

    pub fn is_split(self) -> bool {
        self.count() > 1
    }
}

/// Per-player virtual sources: the web glue fills slot *n* from the host's
/// `gx:input` messages that name `"player": n + 1` and from browser
/// gamepad *n* (the touch overlay is slot 0); a native host may fill it
/// too. Set `active` when you fill it, so player 1 stops reading the
/// unioned [`VirtualInput`].
#[derive(Resource, Debug, Clone, Copy, Default, PartialEq)]
pub struct VirtualPlayers {
    pub players: [VirtualInput; MAX_PLAYERS],
    /// Some source fills these slots (the web glue always does).
    pub active: bool,
}

/// Per-player accumulators for the tick path (the per-player twin of
/// [`InputAccumulator`]); a replay feeder writes these.
#[derive(Resource, Debug, Clone, Copy, Default, PartialEq)]
pub struct PlayerAccumulators(pub [InputAccumulator; MAX_PLAYERS]);

/// Each player's previous-tick held set, for edges.
#[derive(Resource, Debug, Clone, Copy, Default, PartialEq)]
pub struct PlayerTickFrames {
    prev: [Buttons; MAX_PLAYERS],
}

impl PlayerTickFrames {
    pub fn prev(&self, player: usize) -> Buttons {
        self.prev.get(player).copied().unwrap_or_default()
    }

    /// Like [`TickFrame::set_prev`](crate::input::TickFrame::set_prev), per
    /// player: restore it on every tick a game skips.
    pub fn set_prev(&mut self, player: usize, prev: Buttons) {
        if let Some(p) = self.prev.get_mut(player) {
            *p = prev;
        }
    }

    pub fn all(&self) -> [Buttons; MAX_PLAYERS] {
        self.prev
    }

    pub fn set_all(&mut self, prev: [Buttons; MAX_PLAYERS]) {
        self.prev = prev;
    }
}

/// Each player's input this frame (the per-player [`GameInput`]).
#[derive(Resource, Debug, Clone, Copy, Default, PartialEq)]
pub struct PlayerInputs(pub [GameInput; MAX_PLAYERS]);

impl PlayerInputs {
    pub fn get(&self, player: usize) -> GameInput {
        self.0.get(player).copied().unwrap_or_default()
    }
}

/// Each player's input this fixed tick (the per-player [`TickInput`]).
/// Sim systems in a split game read this; a replay records it.
#[derive(Resource, Debug, Clone, Copy, Default, PartialEq)]
pub struct TickPlayers(pub [TickInput; MAX_PLAYERS]);

impl TickPlayers {
    pub fn get(&self, player: usize) -> TickInput {
        self.0.get(player).copied().unwrap_or_default()
    }
}

/// Previous frame's held set per player, for the per-frame view.
#[derive(Resource, Debug, Default)]
pub struct PlayerFrames {
    prev: [Buttons; MAX_PLAYERS],
}

/// The split keyboard: which canon buttons `player` (0-based) holds when
/// the keyboard is shared by `players`. With one player this is exactly
/// [`map_keys`].
pub fn split_keys(pressed: impl Fn(KeyCode) -> bool, player: usize, players: usize) -> Buttons {
    if players <= 1 {
        return if player == 0 {
            map_keys(pressed)
        } else {
            Buttons::NONE
        };
    }
    use bevy::input::keyboard::KeyCode::*;
    let any = |keys: &[KeyCode]| keys.iter().any(|&k| pressed(k));
    let mut b = Buttons::NONE;
    let (up, down, left, right, a, bb): (
        &[KeyCode],
        &[KeyCode],
        &[KeyCode],
        &[KeyCode],
        &[KeyCode],
        &[KeyCode],
    ) = match player {
        0 => (
            &[KeyW],
            &[KeyS],
            &[KeyA],
            &[KeyD],
            &[Space, KeyZ, KeyF],
            &[ShiftLeft, KeyX, KeyG],
        ),
        1 => (
            &[ArrowUp],
            &[ArrowDown],
            &[ArrowLeft],
            &[ArrowRight],
            &[Period, ControlRight, Numpad0],
            &[Slash, ShiftRight, NumpadDecimal],
        ),
        _ => return Buttons::NONE,
    };
    for (keys, bit) in [
        (up, Buttons::UP),
        (down, Buttons::DOWN),
        (left, Buttons::LEFT),
        (right, Buttons::RIGHT),
        (a, Buttons::A),
        (bb, Buttons::B),
    ] {
        if any(keys) {
            b |= bit;
        }
    }
    if player == 0 {
        if pressed(Enter) {
            b |= Buttons::START;
        }
        if pressed(Escape) {
            b |= Buttons::PAUSE;
        }
    }
    b
}

/// Which player gamepad number `index` (connection order) belongs to.
pub fn pad_player(index: usize, players: usize) -> Option<usize> {
    if players <= 1 {
        Some(0)
    } else {
        (index < players).then_some(index)
    }
}

/// One frame's raw per-player sources: held, newly latched, analog.
fn gather(
    keyboard: &ButtonInput<KeyCode>,
    gamepads: &Query<(Entity, &Gamepad)>,
    virt: &VirtualInput,
    vplayers: &VirtualPlayers,
    players: usize,
) -> [(Buttons, Buttons, Vec2); MAX_PLAYERS] {
    let mut out = [(Buttons::NONE, Buttons::NONE, Vec2::ZERO); MAX_PLAYERS];
    for (p, slot) in out.iter_mut().enumerate().take(players) {
        slot.0 |= split_keys(|k| keyboard.pressed(k), p, players);
        slot.1 |= split_keys(|k| keyboard.just_pressed(k), p, players);
    }
    let mut pads: Vec<(Entity, &Gamepad)> = gamepads.iter().collect();
    pads.sort_by_key(|(e, _)| *e);
    for (i, (_, pad)) in pads.iter().enumerate() {
        if let Some(p) = pad_player(i, players) {
            out[p].0 |= map_gamepad(|b| pad.pressed(b));
            out[p].1 |= map_gamepad(|b| pad.just_pressed(b));
            out[p].2 += apply_deadzone(pad.left_stick());
        }
    }
    if vplayers.active {
        for (p, slot) in out.iter_mut().enumerate().take(players) {
            let v = &vplayers.players[p];
            slot.0 |= v.held;
            slot.1 |= v.latched;
            slot.2 += v.axis;
        }
    } else {
        out[0].0 |= virt.held;
        out[0].1 |= virt.latched;
        out[0].2 += virt.axis;
    }
    out
}

/// `PreUpdate`, after Bevy's input systems and before the canon collectors
/// (which consume the virtual latches): folds each player's devices into
/// [`PlayerAccumulators`].
pub fn accumulate_players(
    split: Res<PlayerSplit>,
    keyboard: Res<ButtonInput<KeyCode>>,
    gamepads: Query<(Entity, &Gamepad)>,
    virt: Res<VirtualInput>,
    vplayers: Res<VirtualPlayers>,
    mut acc: ResMut<PlayerAccumulators>,
) {
    let players = split.count();
    let raw = gather(&keyboard, &gamepads, &virt, &vplayers, players);
    for (p, (held, latched, axis)) in raw.into_iter().enumerate() {
        let a = &mut acc.0[p];
        a.held = held;
        a.latched |= latched;
        a.axis = axis;
    }
}

/// `PreUpdate`, after [`accumulate_players`] and before the canon
/// collectors: the per-frame [`PlayerInputs`]. Consumes the
/// [`VirtualPlayers`] latches (the canon `collect_input` consumes the
/// unioned one). Unsplit, player 1 is filled from the
/// canon [`GameInput`] by [`mirror_frame_union`] instead.
pub fn collect_players(
    split: Res<PlayerSplit>,
    keyboard: Res<ButtonInput<KeyCode>>,
    gamepads: Query<(Entity, &Gamepad)>,
    virt: Res<VirtualInput>,
    mut vplayers: ResMut<VirtualPlayers>,
    mut frames: ResMut<PlayerFrames>,
    mut out: ResMut<PlayerInputs>,
) {
    let players = split.count();
    let raw = gather(&keyboard, &gamepads, &virt, &vplayers, players);
    // Both views have seen this frame's per-player taps now.
    for v in &mut vplayers.players {
        v.latched = Buttons::NONE;
    }
    for (p, (held, latched, axis)) in raw.into_iter().enumerate() {
        if p >= players {
            frames.prev[p] = Buttons::NONE;
            out.0[p] = GameInput::default();
            continue;
        }
        let e = edges(frames.prev[p], held, latched);
        frames.prev[p] = e.held;
        out.0[p] = derive(e, axis);
    }
}

/// `PreUpdate`, after `collect_input`: unsplit, player 1's frame view is
/// the canon union, bit for bit.
pub fn mirror_frame_union(
    split: Res<PlayerSplit>,
    union: Res<GameInput>,
    mut out: ResMut<PlayerInputs>,
) {
    if !split.is_split() {
        out.0[0] = *union;
    }
}

/// `FixedPreUpdate`, in `TickInputSet::Collect` after `collect_tick_input`:
/// each player's tick from their accumulator, the stick quantized exactly
/// as the union's. Unsplit, player 1 is the union's tick, bit for bit.
pub fn collect_tick_players(
    split: Res<PlayerSplit>,
    union: Res<TickInput>,
    mut acc: ResMut<PlayerAccumulators>,
    mut frames: ResMut<PlayerTickFrames>,
    mut ticks: ResMut<TickPlayers>,
) {
    let players = split.count();
    for p in 0..MAX_PLAYERS {
        let a = &mut acc.0[p];
        let latched = core::mem::take(&mut a.latched);
        if !split.is_split() {
            ticks.0[p] = if p == 0 { *union } else { TickInput::default() };
            frames.prev[p] = if p == 0 {
                union.edges.held
            } else {
                Buttons::NONE
            };
            continue;
        }
        if p >= players {
            ticks.0[p] = TickInput::default();
            frames.prev[p] = Buttons::NONE;
            continue;
        }
        let (qx, qy) = quantize_axis(a.axis);
        let e = edges(frames.prev[p], a.held, latched);
        frames.prev[p] = e.held;
        ticks.0[p] = TickInput {
            input: derive(e, dequantize_axis(qx, qy)),
            axis: (qx, qy),
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    fn keys(set: &[KeyCode], player: usize, players: usize) -> Buttons {
        let s: HashSet<KeyCode> = set.iter().copied().collect();
        split_keys(|k| s.contains(&k), player, players)
    }

    #[test]
    fn one_player_is_the_canon_keyboard() {
        use KeyCode::*;
        for set in [
            &[ArrowLeft, KeyZ][..],
            &[KeyW, ShiftLeft],
            &[Enter],
            &[Escape],
        ] {
            let s: HashSet<KeyCode> = set.iter().copied().collect();
            assert_eq!(keys(set, 0, 1), map_keys(|k| s.contains(&k)));
            assert!(keys(set, 1, 1).is_empty());
        }
    }

    #[test]
    fn two_players_split_the_keyboard_in_half() {
        use KeyCode::*;
        assert_eq!(keys(&[KeyA, Space], 0, 2), Buttons::LEFT | Buttons::A);
        assert!(keys(&[KeyA, Space], 1, 2).is_empty());
        assert_eq!(keys(&[ArrowUp, Slash], 1, 2), Buttons::UP | Buttons::B);
        assert!(keys(&[ArrowUp, Slash], 0, 2).is_empty());
        assert_eq!(keys(&[KeyF, KeyG], 0, 2), Buttons::A | Buttons::B);
        assert_eq!(keys(&[Period, ShiftRight], 1, 2), Buttons::A | Buttons::B);
        // Start and pause belong to player 1.
        assert_eq!(
            keys(&[Enter, Escape], 0, 2),
            Buttons::START | Buttons::PAUSE
        );
        assert!(keys(&[Enter, Escape], 1, 2).is_empty());
        // Players 3 and 4 have no keyboard.
        assert!(keys(&[KeyA, ArrowUp], 2, 4).is_empty());
    }

    #[test]
    fn pads_go_to_their_player_in_order() {
        assert_eq!(pad_player(3, 1), Some(0));
        assert_eq!(pad_player(0, 2), Some(0));
        assert_eq!(pad_player(1, 2), Some(1));
        assert_eq!(pad_player(2, 2), None);
        assert_eq!(PlayerSplit { players: 9 }.count(), MAX_PLAYERS);
        assert_eq!(PlayerSplit { players: 0 }.count(), 1);
    }

    fn app(players: u8) -> App {
        let mut app = App::new();
        app.init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<VirtualInput>()
            .init_resource::<VirtualPlayers>()
            .insert_resource(PlayerSplit { players })
            .init_resource::<crate::input::InputAccumulator>()
            .init_resource::<crate::input::TickFrame>()
            .init_resource::<TickInput>()
            .init_resource::<PlayerAccumulators>()
            .init_resource::<PlayerTickFrames>()
            .init_resource::<TickPlayers>()
            .init_resource::<PlayerInputs>()
            .init_resource::<PlayerFrames>()
            .add_systems(
                PreUpdate,
                (
                    (accumulate_players, collect_players).chain(),
                    crate::input::accumulate_input,
                ),
            )
            .add_systems(
                FixedPreUpdate,
                (crate::input::collect_tick_input, collect_tick_players).chain(),
            );
        app
    }

    fn press(app: &mut App, k: KeyCode) {
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(k);
    }

    #[test]
    fn unsplit_player_one_is_the_union_tick() {
        let mut app = app(1);
        press(&mut app, KeyCode::ArrowRight);
        press(&mut app, KeyCode::KeyZ);
        app.world_mut().run_schedule(PreUpdate);
        app.world_mut().run_schedule(FixedPreUpdate);
        let union = *app.world().resource::<TickInput>();
        let p = *app.world().resource::<TickPlayers>();
        assert_eq!(p.0[0], union);
        assert!(union.primary_just_pressed);
        assert_eq!(p.0[1], TickInput::default());
    }

    #[test]
    fn split_ticks_give_each_player_their_own_half() {
        let mut app = app(2);
        press(&mut app, KeyCode::KeyD);
        press(&mut app, KeyCode::Period);
        app.world_mut().run_schedule(PreUpdate);
        app.world_mut().run_schedule(FixedPreUpdate);
        let p = *app.world().resource::<TickPlayers>();
        assert_eq!(p.0[0].move_x, 1.0);
        assert!(!p.0[0].primary_held);
        assert_eq!(p.0[1].move_x, 0.0);
        assert!(p.0[1].primary_just_pressed && p.0[1].primary_held);
        // The canon union is unchanged by the split: it sees the canon D,
        // not the right half's Period (which is not a canon key).
        let union = *app.world().resource::<TickInput>();
        assert!(!union.primary_held && union.move_x == 1.0);
        // Held into the next tick: no second press edge.
        app.world_mut().run_schedule(PreUpdate);
        app.world_mut().run_schedule(FixedPreUpdate);
        assert!(!app.world().resource::<TickPlayers>().0[1].primary_just_pressed);
    }

    #[test]
    fn a_sub_tick_tap_from_a_virtual_player_latches_for_that_player() {
        let mut app = app(2);
        {
            let mut v = app.world_mut().resource_mut::<VirtualPlayers>();
            v.active = true;
            v.players[1].latched = Buttons::B;
        }
        app.world_mut().run_schedule(PreUpdate);
        // The frame view saw it and consumed the latch...
        assert!(app.world().resource::<PlayerInputs>().0[1].secondary_just_pressed);
        assert!(
            app.world().resource::<VirtualPlayers>().players[1]
                .latched
                .is_empty()
        );
        // ...and the tick path still has it.
        app.world_mut().run_schedule(FixedPreUpdate);
        let p = *app.world().resource::<TickPlayers>();
        assert!(p.0[1].secondary_just_pressed && !p.0[1].secondary_held);
        assert!(!p.0[0].secondary_just_pressed);
    }

    #[test]
    fn the_unioned_virtual_source_is_player_one_until_slots_are_filled() {
        let mut app = app(2);
        app.world_mut()
            .resource_mut::<VirtualInput>()
            .set_held(Buttons::A);
        app.world_mut().run_schedule(PreUpdate);
        app.world_mut().run_schedule(FixedPreUpdate);
        let p = *app.world().resource::<TickPlayers>();
        assert!(p.0[0].primary_held && !p.0[1].primary_held);
    }

    #[test]
    fn a_feeder_writing_the_accumulators_reproduces_the_edges() {
        let mut app = app(2);
        // No PreUpdate: a replay feeder writes the accumulators directly.
        app.world_mut().resource_mut::<PlayerAccumulators>().0[1] = InputAccumulator {
            held: Buttons::A,
            latched: Buttons::NONE,
            axis: Vec2::new(0.5, 0.0),
        };
        app.world_mut().run_schedule(FixedPreUpdate);
        let t = app.world().resource::<TickPlayers>().0[1];
        assert!(t.primary_just_pressed);
        assert_eq!(t.axis, quantize_axis(Vec2::new(0.5, 0.0)));
        assert_eq!(
            app.world().resource::<PlayerTickFrames>().prev(1),
            Buttons::A
        );
    }
}
