use bevy::prelude::*;
use rand::seq::SliceRandom;
use rand::Rng;

mod audio;
mod enemy;
mod gold;
mod meta;
mod palette;
mod player;
mod signal;
mod tile;

use audio::{AudioFxPlugin, AudioSettings, PlaySfx, SfxKind};
use enemy::{spawn_all_enemies, Enemy, EnemyActivity, EnemyPlugin};
use gold::{Gold, GoldDisplayText, GoldParticle, GoldPlugin, OreStats, VictoryUi};
use meta::{PerkSlot, Perks, PlayerLives};
use player::{
    finished_timer, Facing, MiningFlash, MiningParticle, Player, PlayerActivity, PlayerPlugin,
    INVULN_DURATION, KNOCKBACK_DURATION,
};
use signal::{Pulse, SignalPlugin};
use tile::{
    player_logical_world, tile_world_pos, GameMap, TilePlugin, MAP_HEIGHT, MAP_WIDTH,
    PLAYER_START, TILE_SIZE,
};

const CAMERA_FOLLOW_SPEED: f32 = 15.0;
const COLLISION_RADIUS: f32 = TILE_SIZE * 0.5;
const SHAKE_DECAY: f32 = 3.8;
const SHAKE_MAX_OFFSET_PX: f32 = 2.5;

// Run gold totals that open a perk draft. Once the pool runs out (or the run
// ends), extra thresholds silently pass.
pub const DRAFT_THRESHOLDS: [u32; 3] = [10, 25, 45];

#[derive(Resource, Default)]
pub struct ScreenShake {
    pub trauma: f32,
}

impl ScreenShake {
    pub fn add(&mut self, amount: f32) {
        self.trauma = (self.trauma + amount).min(1.0);
    }
}

#[derive(Component)]
pub struct MainCamera;

#[derive(Resource)]
pub struct PixelFont(pub Handle<Font>);

#[derive(Component)]
struct GameOverUi;

#[derive(Component)]
struct SignalLostBlink;

#[derive(Component)]
struct IntroUi;

#[derive(Component)]
struct PerkChoiceUi;

#[derive(Component)]
struct PerkCard {
    index: usize,
}

#[derive(Component)]
struct PauseMenuUi;

#[derive(Component)]
struct PauseMenuItem {
    index: usize,
}

#[derive(Component)]
struct SettingsMenuUi;

#[derive(Component)]
struct VolumeBarFill;

#[derive(Component)]
struct VolumeValueText;

#[derive(Component)]
struct VolumeLabelText;

#[derive(Component)]
struct SfxToggleText;

#[derive(Component)]
struct SfxLabelText;

#[derive(Resource, Default)]
struct PauseMenuState {
    cursor: usize,
}

#[derive(Resource, Default)]
struct SettingsMenuState {
    cursor: usize,
}

const PAUSE_MENU_ITEMS: [&str; 3] = ["RESUME", "SETTINGS", "QUIT"];

#[derive(Clone, Copy, PartialEq, Eq)]
enum SettingsRow {
    Volume,
    SfxToggle,
}

const SETTINGS_ROWS: [SettingsRow; 2] = [SettingsRow::Volume, SettingsRow::SfxToggle];
const VOLUME_STEP: f32 = 0.1;
const VOLUME_BAR_WIDTH_PX: f32 = 240.0;

// How many draft thresholds have fired this run (next_idx 0..=len).
#[derive(Resource, Default)]
pub struct RunGoldProgress {
    pub next_idx: usize,
}

// Pending draft state. `choices` empty == no draft active.
#[derive(Resource, Default)]
struct PendingDraft {
    choices: Vec<PerkSlot>,
    cursor: usize,
}

#[derive(States, Default, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GameState {
    #[default]
    Intro,
    Playing,
    GameOver,
    Victory,
    // Mid-run pause for picking 1 of 3 perk cards. Playing systems are gated
    // by run_if(Playing) so the world freezes while the menu is up.
    PerkChoice,
    // ESC menu over the play scene. Time<Virtual> is paused so non-gated
    // visual systems (pulses, particles) freeze too.
    Paused,
    // Sub-screen reached from the pause menu — volume + sfx toggle.
    Settings,
}

fn in_end_screen(state: Res<State<GameState>>) -> bool {
    matches!(state.get(), GameState::GameOver | GameState::Victory)
}

fn main() {
    let mut app = App::new();
    app.add_plugins(
        DefaultPlugins
            .set(WindowPlugin {
                primary_window: Some(Window {
                    title: "LD59 · Signal".to_string(),
                    resolution: (1280u32, 720u32).into(),
                    canvas: Some("#bevy-canvas".to_string()),
                    prevent_default_event_handling: true,
                    ..default()
                }),
                ..default()
            })
            .set(ImagePlugin::default_nearest()),
    );
    // Font must exist before state transitions run — OnEnter for the default
    // state fires before PreStartup/Startup, so we load it here.
    {
        let asset_server = app.world().resource::<AssetServer>();
        let font = PixelFont(asset_server.load("fonts/m5x7.ttf"));
        app.insert_resource(font);
    }
    app.add_plugins((
        TilePlugin,
        PlayerPlugin,
        EnemyPlugin,
        SignalPlugin,
        GoldPlugin,
        AudioFxPlugin,
    ))
    .init_state::<GameState>()
    .init_resource::<Perks>()
    .init_resource::<PlayerLives>()
    .init_resource::<ScreenShake>()
    .init_resource::<RunGoldProgress>()
    .init_resource::<PendingDraft>()
    .init_resource::<PauseMenuState>()
    .init_resource::<SettingsMenuState>()
    .insert_resource(ClearColor(palette::bg()))
    .add_systems(Startup, setup)
    .add_systems(
        Update,
        (
            handle_enemy_collision.run_if(in_state(GameState::Playing)),
            maybe_trigger_draft.run_if(in_state(GameState::Playing)),
            pause_input.run_if(in_state(GameState::Playing)),
            intro_input.run_if(in_state(GameState::Intro)),
            perk_choice_input.run_if(in_state(GameState::PerkChoice)),
            update_perk_card_highlight.run_if(in_state(GameState::PerkChoice)),
            (pause_menu_input, update_pause_menu_highlight)
                .run_if(in_state(GameState::Paused)),
            (settings_input, refresh_settings_ui).run_if(in_state(GameState::Settings)),
            end_screen_input.run_if(in_end_screen),
            animate_signal_lost.run_if(in_state(GameState::GameOver)),
        ),
    )
    .add_systems(OnEnter(GameState::Intro), spawn_intro_ui)
    // Fresh-run reset hangs off OnExit(Intro) rather than OnEnter(Playing):
    // Intro→Playing fires this, but PerkChoice→Playing does NOT — so a draft
    // resumes without wiping the map.
    .add_systems(
        OnExit(GameState::Intro),
        (despawn_intro_ui, start_new_run).chain(),
    )
    .add_systems(OnEnter(GameState::GameOver), spawn_game_over_ui)
    .add_systems(OnEnter(GameState::PerkChoice), spawn_perk_choice_ui)
    .add_systems(OnExit(GameState::PerkChoice), despawn_perk_choice_ui)
    .add_systems(
        OnEnter(GameState::Paused),
        (freeze_time_for_menu, spawn_pause_menu_ui).chain(),
    )
    .add_systems(OnExit(GameState::Paused), despawn_pause_menu_ui)
    .add_systems(
        OnEnter(GameState::Settings),
        (freeze_time_for_menu, spawn_settings_ui).chain(),
    )
    .add_systems(OnExit(GameState::Settings), despawn_settings_ui)
    .add_systems(OnEnter(GameState::Playing), unfreeze_time_for_play)
    .add_systems(PostUpdate, camera_follow)
    .run();
}

fn setup(mut commands: Commands) {
    let start = tile_world_pos(PLAYER_START.x, PLAYER_START.y);
    commands.spawn((
        MainCamera,
        Camera2d,
        Projection::from(OrthographicProjection {
            scale: 0.25,
            ..OrthographicProjection::default_2d()
        }),
        Transform::from_xyz(start.x, start.y, 0.0),
    ));
}

// Trauma applied on each non-lethal hit — bigger than any mining shake so the
// miner feels the impact over the existing feedback layer.
const TRAUMA_HURT: f32 = 0.85;

// Decide which cardinal to push along given the world-space vector from enemy
// → player. Falls back to the player's facing (opposite of) when the two are
// effectively on top of each other — happens when a player walks straight into
// an enemy and their transforms land on the same cell.
fn push_cardinal(delta: Vec2, player_facing: Facing) -> IVec2 {
    const EPS: f32 = 0.01;
    if delta.length_squared() < EPS {
        return -player_facing.delta();
    }
    if delta.x.abs() >= delta.y.abs() {
        IVec2::new(delta.x.signum() as i32, 0)
    } else {
        IVec2::new(0, delta.y.signum() as i32)
    }
}

// Resolve a knockback target tile: walk one step in `dir`; if that tile is
// passable, move there; otherwise the entity bumps the wall (bumped = true,
// grid_pos unchanged).
fn knockback_target(map: &GameMap, from: IVec2, dir: IVec2) -> (IVec2, bool) {
    let candidate = from + dir;
    let passable = map
        .get(candidate.x, candidate.y)
        .map(|k| k.is_passable())
        .unwrap_or(false);
    if passable {
        (candidate, false)
    } else {
        (from, true)
    }
}

fn handle_enemy_collision(
    map: Res<GameMap>,
    mut lives: ResMut<PlayerLives>,
    mut next_state: ResMut<NextState<GameState>>,
    mut shake: ResMut<ScreenShake>,
    mut sfx: MessageWriter<PlaySfx>,
    mut players: Query<(&mut Player, &Transform), Without<Enemy>>,
    mut enemies: Query<(&mut Enemy, &Transform), Without<Player>>,
) {
    let Ok((mut player, player_tf)) = players.single_mut() else {
        return;
    };
    // I-frames swallow overlaps — the enemy can drift through without landing
    // a second hit during the mercy window.
    if !player.invuln.is_finished() {
        return;
    }
    let pp = Vec2::new(player_tf.translation.x, player_tf.translation.y);
    let player_facing = player.facing;
    let player_grid = player.grid_pos;

    for (mut enemy, enemy_tf) in &mut enemies {
        let ep = Vec2::new(enemy_tf.translation.x, enemy_tf.translation.y);
        if pp.distance(ep) >= COLLISION_RADIUS {
            continue;
        }

        let player_push = push_cardinal(pp - ep, player_facing);
        let enemy_push = -player_push;
        let (p_to, p_bumped) = knockback_target(&map, player_grid, player_push);
        let (e_to, e_bumped) = knockback_target(&map, enemy.grid_pos, enemy_push);

        let push_vec = Vec2::new(player_push.x as f32, player_push.y as f32);
        player.activity = PlayerActivity::Knockback {
            from: player_grid,
            to: p_to,
            push: push_vec,
            bumped: p_bumped,
            timer: Timer::from_seconds(KNOCKBACK_DURATION, TimerMode::Once),
        };
        player.mining_progress = None;
        player.invuln = Timer::from_seconds(INVULN_DURATION, TimerMode::Once);

        enemy.activity = EnemyActivity::Knockback {
            from: enemy.grid_pos,
            to: e_to,
            push: -push_vec,
            bumped: e_bumped,
            timer: Timer::from_seconds(KNOCKBACK_DURATION, TimerMode::Once),
        };

        lives.current = lives.current.saturating_sub(1);
        shake.add(TRAUMA_HURT);
        sfx.write(PlaySfx::new(SfxKind::Hurt));
        if lives.current == 0 {
            next_state.set(GameState::GameOver);
        }
        return;
    }
}

fn spawn_game_over_ui(mut commands: Commands, font: Res<PixelFont>) {
    commands
        .spawn((
            GameOverUi,
            Node {
                position_type: PositionType::Absolute,
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(8.0),
                ..default()
            },
            // Opaque so the mining scene is hidden — the death screen reads cleanly
            // without fighting for attention with half-visible pixel rubble behind it.
            BackgroundColor(palette::bg()),
        ))
        .with_children(|parent| {
            parent.spawn((
                SignalLostBlink,
                Text::new("SIGNAL LOST"),
                TextFont {
                    font: font.0.clone(),
                    font_size: 72.0,
                    ..default()
                },
                TextColor(palette::accent()),
            ));
            parent.spawn((
                Text::new("// the dark closes in"),
                TextFont {
                    font: font.0.clone(),
                    font_size: 22.0,
                    ..default()
                },
                TextColor(palette::mid()),
            ));
            parent.spawn((
                GoldDisplayText,
                Text::new("0 recovered"),
                TextFont {
                    font: font.0.clone(),
                    font_size: 24.0,
                    ..default()
                },
                TextColor(palette::accent()),
            ));
            parent.spawn((
                Text::new("any key  ·  return to surface"),
                TextFont {
                    font: font.0.clone(),
                    font_size: 18.0,
                    ..default()
                },
                TextColor(palette::mid().with_alpha(0.6)),
            ));
        });
}

// Pulse SIGNAL LOST alpha between 0.35 and 1.0 at ~1.8 Hz — slower than a heartbeat so
// it reads as "signal faltering" rather than "strobe".
fn animate_signal_lost(
    time: Res<Time>,
    mut texts: Query<&mut TextColor, With<SignalLostBlink>>,
) {
    let t = (time.elapsed_secs() * std::f32::consts::TAU * 1.8).sin() * 0.5 + 0.5;
    let alpha = 0.35 + 0.65 * t;
    for mut color in &mut texts {
        color.0 = palette::accent().with_alpha(alpha);
    }
}

// Fires on OnExit(Intro): prepare a fresh run. Does NOT fire on PerkChoice→Playing,
// so in-run drafts resume without wiping the map.
// One `Or<...>` filter keeps us under Bevy's 16-param system limit; all of these
// entity kinds get wiped on a fresh run anyway.
type DespawnOnNewRun = Or<(
    With<Enemy>,
    With<Pulse>,
    With<GoldParticle>,
    With<MiningParticle>,
    With<MiningFlash>,
    With<VictoryUi>,
    With<GameOverUi>,
)>;

fn start_new_run(
    mut commands: Commands,
    mut map: ResMut<GameMap>,
    mut gold: ResMut<Gold>,
    mut ore_stats: ResMut<OreStats>,
    mut shake: ResMut<ScreenShake>,
    mut perks: ResMut<Perks>,
    mut lives: ResMut<PlayerLives>,
    mut gold_progress: ResMut<RunGoldProgress>,
    mut pending: ResMut<PendingDraft>,
    mut players: Query<(&mut Player, &mut Transform), Without<Enemy>>,
    stale_entities: Query<Entity, DespawnOnNewRun>,
) {
    *map = GameMap::new();
    gold.0 = 0;
    ore_stats.mined = 0;
    shake.trauma = 0.0;
    *perks = Perks::default();
    *lives = PlayerLives::default();
    *gold_progress = RunGoldProgress::default();
    pending.choices.clear();
    pending.cursor = 0;

    if let Ok((mut player, mut tf)) = players.single_mut() {
        player.grid_pos = PLAYER_START;
        player.facing = Facing::Down;
        player.activity = PlayerActivity::Idle;
        player.mining_progress = None;
        player.invuln = finished_timer();
        let p = tile_world_pos(PLAYER_START.x, PLAYER_START.y);
        tf.translation.x = p.x;
        tf.translation.y = p.y;
    }

    for e in &stale_entities {
        commands.entity(e).despawn();
    }

    spawn_all_enemies(&mut commands, &map);
}

// End-of-run screens: any key returns to Intro.
fn end_screen_input(
    input: Res<ButtonInput<KeyCode>>,
    mut next_state: ResMut<NextState<GameState>>,
    game_over_ui: Query<Entity, With<GameOverUi>>,
    victory_ui: Query<Entity, With<VictoryUi>>,
    mut commands: Commands,
) {
    if input.get_just_pressed().next().is_none() {
        return;
    }
    for e in &game_over_ui {
        commands.entity(e).despawn();
    }
    for e in &victory_ui {
        commands.entity(e).despawn();
    }
    next_state.set(GameState::Intro);
}

// ---- Intro ----

fn spawn_intro_ui(mut commands: Commands, font: Res<PixelFont>) {
    commands
        .spawn((
            IntroUi,
            Node {
                position_type: PositionType::Absolute,
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(14.0),
                ..default()
            },
            BackgroundColor(palette::bg()),
        ))
        .with_children(|parent| {
            parent.spawn((
                Text::new("LD59 · SIGNAL"),
                TextFont {
                    font: font.0.clone(),
                    font_size: 72.0,
                    ..default()
                },
                TextColor(palette::accent()),
            ));
            parent.spawn((
                Text::new("follow the pulse · find the gold"),
                TextFont {
                    font: font.0.clone(),
                    font_size: 24.0,
                    ..default()
                },
                TextColor(palette::mid().with_alpha(0.7)),
            ));
            parent.spawn((
                Node {
                    margin: UiRect::top(Val::Px(24.0)),
                    ..default()
                },
                Text::new("[ ENTER ] dive"),
                TextFont {
                    font: font.0.clone(),
                    font_size: 28.0,
                    ..default()
                },
                TextColor(palette::mid()),
            ));
        });
}

fn despawn_intro_ui(mut commands: Commands, intros: Query<Entity, With<IntroUi>>) {
    for e in &intros {
        commands.entity(e).despawn();
    }
}

fn intro_input(
    input: Res<ButtonInput<KeyCode>>,
    mut next_state: ResMut<NextState<GameState>>,
) {
    if input.just_pressed(KeyCode::Enter)
        || input.just_pressed(KeyCode::NumpadEnter)
        || input.just_pressed(KeyCode::Space)
    {
        next_state.set(GameState::Playing);
    }
}

// ---- Perk draft ----

fn maybe_trigger_draft(
    gold: Res<Gold>,
    mut gold_progress: ResMut<RunGoldProgress>,
    mut pending: ResMut<PendingDraft>,
    perks: Res<Perks>,
    lives: Res<PlayerLives>,
    mut next_state: ResMut<NextState<GameState>>,
) {
    // Walk forward through any thresholds we've crossed this frame. Empty pool
    // skips the draft but still consumes the threshold.
    while gold_progress.next_idx < DRAFT_THRESHOLDS.len()
        && gold.0 >= DRAFT_THRESHOLDS[gold_progress.next_idx]
    {
        gold_progress.next_idx += 1;
        let choices = roll_draft_choices(&perks, &lives);
        if choices.is_empty() {
            continue;
        }
        pending.choices = choices;
        pending.cursor = 0;
        next_state.set(GameState::PerkChoice);
        return;
    }
}

fn roll_draft_choices(perks: &Perks, lives: &PlayerLives) -> Vec<PerkSlot> {
    let mut pool: Vec<PerkSlot> = PerkSlot::ALL
        .iter()
        .copied()
        .filter(|s| s.eligible(perks, lives))
        .collect();
    pool.shuffle(&mut rand::thread_rng());
    pool.truncate(3);
    pool
}

fn spawn_perk_choice_ui(
    mut commands: Commands,
    font: Res<PixelFont>,
    pending: Res<PendingDraft>,
) {
    let font_handle = font.0.clone();
    commands
        .spawn((
            PerkChoiceUi,
            Node {
                position_type: PositionType::Absolute,
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(14.0),
                ..default()
            },
            BackgroundColor(palette::bg().with_alpha(0.94)),
        ))
        .with_children(|parent| {
            parent.spawn((
                Text::new("SIGNAL INSIGHT"),
                TextFont {
                    font: font_handle.clone(),
                    font_size: 44.0,
                    ..default()
                },
                TextColor(palette::accent()),
            ));
            parent.spawn((
                Text::new("claim one  ·  keep digging"),
                TextFont {
                    font: font_handle.clone(),
                    font_size: 18.0,
                    ..default()
                },
                TextColor(palette::mid().with_alpha(0.7)),
            ));
            parent
                .spawn((Node {
                    flex_direction: FlexDirection::Row,
                    column_gap: Val::Px(14.0),
                    margin: UiRect::top(Val::Px(16.0)),
                    ..default()
                },))
                .with_children(|row| {
                    for (i, slot) in pending.choices.iter().enumerate() {
                        let highlighted = pending.cursor == i;
                        let bg_alpha = if highlighted { 0.18 } else { 0.04 };
                        let label_color = if highlighted {
                            palette::accent()
                        } else {
                            palette::mid()
                        };
                        row.spawn((
                            PerkCard { index: i },
                            Node {
                                width: Val::Px(220.0),
                                min_height: Val::Px(150.0),
                                padding: UiRect::all(Val::Px(14.0)),
                                flex_direction: FlexDirection::Column,
                                row_gap: Val::Px(8.0),
                                ..default()
                            },
                            BackgroundColor(palette::mid().with_alpha(bg_alpha)),
                        ))
                        .with_children(|card| {
                            card.spawn((
                                Text::new(format!("[{}]  {}", i + 1, slot.label())),
                                TextFont {
                                    font: font_handle.clone(),
                                    font_size: 22.0,
                                    ..default()
                                },
                                TextColor(label_color),
                            ));
                            card.spawn((
                                Text::new(slot.description()),
                                TextFont {
                                    font: font_handle.clone(),
                                    font_size: 16.0,
                                    ..default()
                                },
                                TextColor(palette::mid().with_alpha(0.85)),
                            ));
                        });
                    }
                });
            parent.spawn((
                Node {
                    margin: UiRect::top(Val::Px(16.0)),
                    ..default()
                },
                Text::new("A/D select  ·  ENTER claim  ·  1/2/3 quick"),
                TextFont {
                    font: font_handle.clone(),
                    font_size: 16.0,
                    ..default()
                },
                TextColor(palette::mid().with_alpha(0.55)),
            ));
        });
}

fn despawn_perk_choice_ui(
    mut commands: Commands,
    ui: Query<Entity, With<PerkChoiceUi>>,
) {
    for e in &ui {
        commands.entity(e).despawn();
    }
}

fn update_perk_card_highlight(
    pending: Res<PendingDraft>,
    mut cards: Query<(&PerkCard, &mut BackgroundColor)>,
) {
    if !pending.is_changed() {
        return;
    }
    for (card, mut bg) in &mut cards {
        let alpha = if pending.cursor == card.index {
            0.18
        } else {
            0.04
        };
        bg.0 = palette::mid().with_alpha(alpha);
    }
}

fn perk_choice_input(
    input: Res<ButtonInput<KeyCode>>,
    mut pending: ResMut<PendingDraft>,
    mut perks: ResMut<Perks>,
    mut lives: ResMut<PlayerLives>,
    mut next_state: ResMut<NextState<GameState>>,
) {
    if pending.choices.is_empty() {
        next_state.set(GameState::Playing);
        return;
    }

    if input.just_pressed(KeyCode::ArrowLeft) || input.just_pressed(KeyCode::KeyA) {
        if pending.cursor > 0 {
            pending.cursor -= 1;
        }
    }
    if input.just_pressed(KeyCode::ArrowRight) || input.just_pressed(KeyCode::KeyD) {
        if pending.cursor + 1 < pending.choices.len() {
            pending.cursor += 1;
        }
    }

    let digits = [KeyCode::Digit1, KeyCode::Digit2, KeyCode::Digit3];
    for (i, key) in digits.iter().enumerate() {
        if input.just_pressed(*key) && i < pending.choices.len() {
            apply_draft_pick(i, &mut pending, &mut perks, &mut lives);
            next_state.set(GameState::Playing);
            return;
        }
    }

    if input.just_pressed(KeyCode::Enter)
        || input.just_pressed(KeyCode::NumpadEnter)
        || input.just_pressed(KeyCode::Space)
    {
        apply_draft_pick(pending.cursor, &mut pending, &mut perks, &mut lives);
        next_state.set(GameState::Playing);
    }
}

fn apply_draft_pick(
    index: usize,
    pending: &mut PendingDraft,
    perks: &mut Perks,
    lives: &mut PlayerLives,
) {
    if let Some(slot) = pending.choices.get(index).copied() {
        slot.apply(perks, lives);
    }
    pending.choices.clear();
    pending.cursor = 0;
}

// ---- Pause + Settings ----

// Freezing Time<Virtual> stops every non-gated visual system (pulses,
// particles, camera lerp) — without it the world keeps animating beneath
// the menu and pulses keep dying off until the scene is empty.
fn freeze_time_for_menu(mut virtual_time: ResMut<Time<Virtual>>) {
    virtual_time.pause();
}

fn unfreeze_time_for_play(mut virtual_time: ResMut<Time<Virtual>>) {
    virtual_time.unpause();
}

fn pause_input(
    input: Res<ButtonInput<KeyCode>>,
    mut next_state: ResMut<NextState<GameState>>,
    mut menu: ResMut<PauseMenuState>,
) {
    if input.just_pressed(KeyCode::Escape) {
        menu.cursor = 0;
        next_state.set(GameState::Paused);
    }
}

fn spawn_pause_menu_ui(
    mut commands: Commands,
    font: Res<PixelFont>,
    menu: Res<PauseMenuState>,
) {
    let font_handle = font.0.clone();
    commands
        .spawn((
            PauseMenuUi,
            Node {
                position_type: PositionType::Absolute,
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(12.0),
                ..default()
            },
            BackgroundColor(palette::bg().with_alpha(0.85)),
        ))
        .with_children(|parent| {
            parent.spawn((
                Text::new("PAUSED"),
                TextFont {
                    font: font_handle.clone(),
                    font_size: 56.0,
                    ..default()
                },
                TextColor(palette::accent()),
            ));
            parent.spawn((
                Node {
                    margin: UiRect::bottom(Val::Px(8.0)),
                    ..default()
                },
                Text::new("// signal held"),
                TextFont {
                    font: font_handle.clone(),
                    font_size: 18.0,
                    ..default()
                },
                TextColor(palette::mid().with_alpha(0.6)),
            ));
            for (i, label) in PAUSE_MENU_ITEMS.iter().enumerate() {
                let highlighted = menu.cursor == i;
                let color = if highlighted {
                    palette::accent()
                } else {
                    palette::mid()
                };
                parent.spawn((
                    PauseMenuItem { index: i },
                    Text::new(format_pause_label(i, label, highlighted)),
                    TextFont {
                        font: font_handle.clone(),
                        font_size: 28.0,
                        ..default()
                    },
                    TextColor(color),
                ));
            }
            parent.spawn((
                Node {
                    margin: UiRect::top(Val::Px(20.0)),
                    ..default()
                },
                Text::new("up/down  ·  enter confirm  ·  esc resume"),
                TextFont {
                    font: font_handle.clone(),
                    font_size: 14.0,
                    ..default()
                },
                TextColor(palette::mid().with_alpha(0.45)),
            ));
        });
}

fn despawn_pause_menu_ui(
    mut commands: Commands,
    ui: Query<Entity, With<PauseMenuUi>>,
) {
    for e in &ui {
        commands.entity(e).despawn();
    }
}

fn format_pause_label(_index: usize, label: &str, highlighted: bool) -> String {
    if highlighted {
        format!("> {} <", label)
    } else {
        format!("  {}  ", label)
    }
}

fn pause_menu_input(
    input: Res<ButtonInput<KeyCode>>,
    mut menu: ResMut<PauseMenuState>,
    mut next_state: ResMut<NextState<GameState>>,
    mut exit: MessageWriter<AppExit>,
) {
    if input.just_pressed(KeyCode::Escape) {
        next_state.set(GameState::Playing);
        return;
    }
    if input.just_pressed(KeyCode::ArrowUp) || input.just_pressed(KeyCode::KeyW) {
        if menu.cursor > 0 {
            menu.cursor -= 1;
        } else {
            menu.cursor = PAUSE_MENU_ITEMS.len() - 1;
        }
    }
    if input.just_pressed(KeyCode::ArrowDown) || input.just_pressed(KeyCode::KeyS) {
        menu.cursor = (menu.cursor + 1) % PAUSE_MENU_ITEMS.len();
    }
    if input.just_pressed(KeyCode::Enter)
        || input.just_pressed(KeyCode::NumpadEnter)
        || input.just_pressed(KeyCode::Space)
    {
        match menu.cursor {
            0 => next_state.set(GameState::Playing),
            1 => next_state.set(GameState::Settings),
            2 => {
                exit.write(AppExit::Success);
            }
            _ => {}
        }
    }
}

fn update_pause_menu_highlight(
    menu: Res<PauseMenuState>,
    mut items: Query<(&PauseMenuItem, &mut Text, &mut TextColor)>,
) {
    if !menu.is_changed() {
        return;
    }
    for (item, mut text, mut color) in &mut items {
        let highlighted = menu.cursor == item.index;
        text.0 = format_pause_label(
            item.index,
            PAUSE_MENU_ITEMS[item.index],
            highlighted,
        );
        color.0 = if highlighted {
            palette::accent()
        } else {
            palette::mid()
        };
    }
}

// ---- Settings panel ----

fn spawn_settings_ui(
    mut commands: Commands,
    font: Res<PixelFont>,
    settings: Res<AudioSettings>,
    menu: Res<SettingsMenuState>,
) {
    let font_handle = font.0.clone();
    commands
        .spawn((
            SettingsMenuUi,
            Node {
                position_type: PositionType::Absolute,
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(18.0),
                ..default()
            },
            BackgroundColor(palette::bg().with_alpha(0.92)),
        ))
        .with_children(|parent| {
            parent.spawn((
                Text::new("SETTINGS"),
                TextFont {
                    font: font_handle.clone(),
                    font_size: 48.0,
                    ..default()
                },
                TextColor(palette::accent()),
            ));

            spawn_volume_row(parent, &font_handle, &settings, menu.cursor);
            spawn_sfx_row(parent, &font_handle, &settings, menu.cursor);

            parent.spawn((
                Node {
                    margin: UiRect::top(Val::Px(20.0)),
                    ..default()
                },
                Text::new("up/down select  ·  left/right adjust  ·  esc back"),
                TextFont {
                    font: font_handle.clone(),
                    font_size: 14.0,
                    ..default()
                },
                TextColor(palette::mid().with_alpha(0.5)),
            ));
        });
}

fn spawn_volume_row(
    parent: &mut ChildSpawnerCommands,
    font: &Handle<Font>,
    settings: &AudioSettings,
    cursor: usize,
) {
    let highlighted = cursor == 0;
    parent
        .spawn((
            Node {
                width: Val::Px(360.0),
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(6.0),
                padding: UiRect::all(Val::Px(8.0)),
                ..default()
            },
        ))
        .with_children(|row| {
            row.spawn((
                Node {
                    flex_direction: FlexDirection::Row,
                    justify_content: JustifyContent::SpaceBetween,
                    align_items: AlignItems::Center,
                    ..default()
                },
            ))
            .with_children(|head| {
                head.spawn((
                    VolumeLabelText,
                    Text::new(volume_label(highlighted)),
                    TextFont {
                        font: font.clone(),
                        font_size: 24.0,
                        ..default()
                    },
                    TextColor(label_color(highlighted)),
                ));
                head.spawn((
                    VolumeValueText,
                    Text::new(format_volume_pct(settings.volume)),
                    TextFont {
                        font: font.clone(),
                        font_size: 20.0,
                        ..default()
                    },
                    TextColor(palette::mid().with_alpha(0.85)),
                ));
            });
            row.spawn((
                Node {
                    width: Val::Px(VOLUME_BAR_WIDTH_PX),
                    height: Val::Px(10.0),
                    ..default()
                },
                BackgroundColor(palette::mid().with_alpha(0.15)),
            ))
            .with_children(|track| {
                track.spawn((
                    VolumeBarFill,
                    Node {
                        width: Val::Px(VOLUME_BAR_WIDTH_PX * settings.volume.clamp(0.0, 1.0)),
                        height: Val::Px(10.0),
                        ..default()
                    },
                    BackgroundColor(palette::accent()),
                ));
            });
        });
}

fn spawn_sfx_row(
    parent: &mut ChildSpawnerCommands,
    font: &Handle<Font>,
    settings: &AudioSettings,
    cursor: usize,
) {
    let highlighted = cursor == 1;
    parent
        .spawn((
            Node {
                width: Val::Px(360.0),
                flex_direction: FlexDirection::Row,
                justify_content: JustifyContent::SpaceBetween,
                align_items: AlignItems::Center,
                padding: UiRect::all(Val::Px(8.0)),
                ..default()
            },
        ))
        .with_children(|row| {
            row.spawn((
                SfxLabelText,
                Text::new(sfx_label(highlighted)),
                TextFont {
                    font: font.clone(),
                    font_size: 24.0,
                    ..default()
                },
                TextColor(label_color(highlighted)),
            ));
            row.spawn((
                SfxToggleText,
                Text::new(sfx_value(settings.sfx_enabled)),
                TextFont {
                    font: font.clone(),
                    font_size: 20.0,
                    ..default()
                },
                TextColor(sfx_value_color(settings.sfx_enabled)),
            ));
        });
}

fn label_color(highlighted: bool) -> Color {
    if highlighted {
        palette::accent()
    } else {
        palette::mid()
    }
}

fn volume_label(highlighted: bool) -> String {
    (if highlighted { "> VOLUME" } else { "  VOLUME" }).to_string()
}

fn sfx_label(highlighted: bool) -> String {
    (if highlighted { "> SFX" } else { "  SFX" }).to_string()
}

fn sfx_value(enabled: bool) -> String {
    (if enabled { "ON" } else { "OFF" }).to_string()
}

fn sfx_value_color(enabled: bool) -> Color {
    if enabled {
        palette::mid().with_alpha(0.85)
    } else {
        palette::mid().with_alpha(0.45)
    }
}

fn format_volume_pct(v: f32) -> String {
    format!("{:>3}%", (v.clamp(0.0, 1.0) * 100.0).round() as i32)
}

fn despawn_settings_ui(
    mut commands: Commands,
    ui: Query<Entity, With<SettingsMenuUi>>,
) {
    for e in &ui {
        commands.entity(e).despawn();
    }
}

fn settings_input(
    input: Res<ButtonInput<KeyCode>>,
    mut settings: ResMut<AudioSettings>,
    mut menu: ResMut<SettingsMenuState>,
    mut next_state: ResMut<NextState<GameState>>,
    mut sfx: MessageWriter<PlaySfx>,
) {
    if input.just_pressed(KeyCode::Escape) {
        next_state.set(GameState::Paused);
        return;
    }
    if input.just_pressed(KeyCode::ArrowUp) || input.just_pressed(KeyCode::KeyW) {
        if menu.cursor > 0 {
            menu.cursor -= 1;
        } else {
            menu.cursor = SETTINGS_ROWS.len() - 1;
        }
    }
    if input.just_pressed(KeyCode::ArrowDown) || input.just_pressed(KeyCode::KeyS) {
        menu.cursor = (menu.cursor + 1) % SETTINGS_ROWS.len();
    }

    let row = SETTINGS_ROWS[menu.cursor];
    let mut adjusted = false;
    match row {
        SettingsRow::Volume => {
            if input.just_pressed(KeyCode::ArrowLeft) || input.just_pressed(KeyCode::KeyA) {
                settings.volume = (settings.volume - VOLUME_STEP).max(0.0);
                adjusted = true;
            }
            if input.just_pressed(KeyCode::ArrowRight) || input.just_pressed(KeyCode::KeyD) {
                settings.volume = (settings.volume + VOLUME_STEP).min(1.0);
                adjusted = true;
            }
        }
        SettingsRow::SfxToggle => {
            let toggled = input.just_pressed(KeyCode::ArrowLeft)
                || input.just_pressed(KeyCode::ArrowRight)
                || input.just_pressed(KeyCode::KeyA)
                || input.just_pressed(KeyCode::KeyD)
                || input.just_pressed(KeyCode::Enter)
                || input.just_pressed(KeyCode::NumpadEnter)
                || input.just_pressed(KeyCode::Space);
            if toggled {
                settings.sfx_enabled = !settings.sfx_enabled;
                adjusted = true;
            }
        }
    }

    // Audible feedback so volume tweaks aren't a silent guess.
    if adjusted && settings.effective_volume() > 0.0 {
        sfx.write(PlaySfx::new(SfxKind::GainScore).with_volume(0.6));
    }
}

fn refresh_settings_ui(
    settings: Res<AudioSettings>,
    menu: Res<SettingsMenuState>,
    mut volume_value: Query<&mut Text, (With<VolumeValueText>, Without<SfxToggleText>)>,
    mut volume_fill: Query<&mut Node, With<VolumeBarFill>>,
    mut sfx_value_q: Query<
        (&mut Text, &mut TextColor),
        (With<SfxToggleText>, Without<VolumeValueText>, Without<VolumeLabelText>, Without<SfxLabelText>),
    >,
    mut volume_label_q: Query<
        (&mut Text, &mut TextColor),
        (With<VolumeLabelText>, Without<SfxLabelText>, Without<VolumeValueText>, Without<SfxToggleText>),
    >,
    mut sfx_label_q: Query<
        (&mut Text, &mut TextColor),
        (With<SfxLabelText>, Without<VolumeLabelText>, Without<VolumeValueText>, Without<SfxToggleText>),
    >,
) {
    if !settings.is_changed() && !menu.is_changed() {
        return;
    }
    for mut t in &mut volume_value {
        t.0 = format_volume_pct(settings.volume);
    }
    for mut node in &mut volume_fill {
        node.width = Val::Px(VOLUME_BAR_WIDTH_PX * settings.volume.clamp(0.0, 1.0));
    }
    for (mut text, mut color) in &mut sfx_value_q {
        text.0 = sfx_value(settings.sfx_enabled);
        color.0 = sfx_value_color(settings.sfx_enabled);
    }
    let volume_hi = menu.cursor == 0;
    let sfx_hi = menu.cursor == 1;
    for (mut text, mut color) in &mut volume_label_q {
        text.0 = volume_label(volume_hi);
        color.0 = label_color(volume_hi);
    }
    for (mut text, mut color) in &mut sfx_label_q {
        text.0 = sfx_label(sfx_hi);
        color.0 = label_color(sfx_hi);
    }
}

fn camera_follow(
    time: Res<Time>,
    windows: Query<&Window>,
    players: Query<(&Player, &Transform), Without<MainCamera>>,
    mut cameras: Query<(&mut Transform, &Projection), With<MainCamera>>,
    mut shake: ResMut<ScreenShake>,
) {
    let Ok(window) = windows.single() else {
        return;
    };
    let Ok((player, player_tf)) = players.single() else {
        return;
    };
    let Ok((mut cam_tf, projection)) = cameras.single_mut() else {
        return;
    };

    let scale = match projection {
        Projection::Orthographic(o) => o.scale,
        _ => 1.0,
    };
    let half_view_w = window.width() * scale * 0.5;
    let half_view_h = window.height() * scale * 0.5;

    let half_map_w = MAP_WIDTH as f32 * TILE_SIZE * 0.5;
    let half_map_h = MAP_HEIGHT as f32 * TILE_SIZE * 0.5;

    let clamp_x = (half_map_w - half_view_w).max(0.0);
    let clamp_y = (half_map_h - half_view_h).max(0.0);

    let raw_target = player_logical_world(player, player_tf);
    let target = Vec2::new(
        raw_target.x.clamp(-clamp_x, clamp_x),
        raw_target.y.clamp(-clamp_y, clamp_y),
    );

    let cur = Vec2::new(cam_tf.translation.x, cam_tf.translation.y);
    let t = (CAMERA_FOLLOW_SPEED * time.delta_secs()).clamp(0.0, 1.0);
    let next = cur.lerp(target, t);

    shake.trauma = (shake.trauma - SHAKE_DECAY * time.delta_secs()).max(0.0);
    let s = shake.trauma * shake.trauma;
    let mut rng = rand::thread_rng();
    let ox: f32 = rng.gen_range(-1.0..=1.0);
    let oy: f32 = rng.gen_range(-1.0..=1.0);
    let offset = Vec2::new(ox, oy) * s * SHAKE_MAX_OFFSET_PX;

    cam_tf.translation.x = (next.x + offset.x).round();
    cam_tf.translation.y = (next.y + offset.y).round();
}
