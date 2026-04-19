use bevy::prelude::*;
use bevy::sprite::Anchor;

use crate::audio::{PlaySfx, SfxKind};
use crate::meta::PlayerLives;
use crate::palette;
use crate::player::Player;
use crate::tile::{depth_at, GameMap, TileKind, MAP_HEIGHT, MAP_WIDTH};
use crate::{GameState, MainCamera, PixelFont};

// Three tiers; sprite atlas frame alone conveys rank (1/2/3 red dots).
pub const ORE_PARTICLES: u32 = 5;
pub const RICH_ORE_PARTICLES: u32 = 10;
pub const GOLD_ORE_PARTICLES: u32 = 15;
const PARTICLE_SIZE: f32 = 3.0;
const PARTICLE_BURST_DURATION: f32 = 0.18;
const PARTICLE_STAGGER: f32 = 0.075;
const PARTICLE_FLIGHT_MAX: f32 = 0.55;
const PARTICLE_INITIAL_BURST: f32 = 44.0;
const PARTICLE_BURST_DRAG: f32 = 4.2;
const PARTICLE_HOMING_RATE: f32 = 13.0;
const PARTICLE_ARRIVAL_DIST: f32 = 5.0;
const PARTICLE_Z: f32 = 0.6;

// Gentler pitch curve — old 1.0 + 0.07*i hit ~1.42 by 6th particle, ~2.68 by 24th.
// With 24 gold particles that was piercing. Drop base and step so 6th ~ 1.22, 24th ~ 1.72.
const SCORE_PITCH_BASE: f32 = 0.85;
const SCORE_PITCH_STEP: f32 = 0.037;
// Score sfx is loud compared to hit sfx; trim 25% overall, gold bursts get another dip
// because their 24 particles stack quickly.
const SCORE_VOLUME: f32 = 0.55;
const SCORE_VOLUME_GOLD: f32 = 0.4;

const HUD_PUNCH_DURATION: f32 = 0.18;
const HUD_PUNCH_SCALE: f32 = 1.5;
// Text2d rasterizes glyphs at `font_size` texels then blits to a sprite that's
// `font_size` world units tall. At projection scale 0.25 (4 screen px per world unit),
// a small font_size like 8 ends up being 8 texels stretched over 32 screen px — blurry.
// Fix: rasterize at the intended *screen pixel* size and shrink the Transform so 1 texel
// maps to 1 screen pixel at our projection scale.
const HUD_FONT_PX: f32 = 32.0;
const HUD_DEPTH_FONT_PX: f32 = 20.0;
// Inverse of the camera projection scale (0.25), so Text2d's texel-sized sprite
// collapses to a world-size that renders 1:1 on screen.
const HUD_WORLD_PER_PX: f32 = 0.25;
// World-space inset from the HUD anchor (camera top-left corner). Particles aim
// at the same offset so the HUD text and particle destination stay aligned.
const HUD_WORLD_INSET_X: f32 = 4.0;
const HUD_WORLD_INSET_Y: f32 = 4.0;
// Vertical offset between the gold and depth readouts (world units).
const HUD_DEPTH_OFFSET_Y: f32 = 10.0;
// Lives dots sit above the gold row — these push the gold/depth text down
// to make room. Dot size + spacing chosen to read as "three pips" at
// projection scale 0.25 (16 screen px each).
const LIVES_ROW_OFFSET_Y: f32 = 7.0;
const LIVES_DOT_SIZE: f32 = 4.0;
const LIVES_DOT_SPACING: f32 = 6.0;
// Cap the HUD offset from the camera. Without this, maximizing the window (which
// grows window.width/height while projection scale is fixed) yanks the HUD to the
// new viewport edge — far from the player. Capping pins the HUD to roughly the
// small-window layout, keeping it close to the game area at any window size.
const HUD_CAM_HALF_W: f32 = 150.0;
const HUD_CAM_HALF_H: f32 = 80.0;

#[derive(Resource, Default)]
pub struct Gold(pub u32);

#[derive(Resource, Default)]
pub struct OreStats {
    pub mined: u32,
    pub total: u32,
}

#[derive(Message)]
pub struct OreMined {
    pub world_pos: Vec2,
    pub particles: u32,
    pub is_gold: bool,
}

#[derive(Component)]
pub struct GoldParticle {
    vel: Vec2,
    age: f32,
    launch_delay: f32,
    pitch: f32,
    volume: f32,
}

#[derive(Component)]
pub struct GoldHudText;

#[derive(Component)]
pub struct DepthHudText;

// One pip per life slot. `index` 0 is the leftmost dot.
#[derive(Component)]
pub struct LivesDot {
    pub index: u8,
}

#[derive(Component)]
pub struct GoldDisplayText;

#[derive(Component)]
pub struct GoldHudPunch {
    timer: Timer,
}

impl Default for GoldHudPunch {
    fn default() -> Self {
        let mut timer = Timer::from_seconds(HUD_PUNCH_DURATION, TimerMode::Once);
        timer.tick(std::time::Duration::from_secs_f32(HUD_PUNCH_DURATION + 1.0));
        Self { timer }
    }
}

#[derive(Component)]
pub struct VictoryUi;

pub struct GoldPlugin;

impl Plugin for GoldPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Gold>()
            .init_resource::<OreStats>()
            .add_message::<OreMined>()
            .add_systems(Startup, (spawn_gold_hud, spawn_lives_hud, init_ore_total))
            .add_systems(
                Update,
                (
                    spawn_particles_on_mine.run_if(in_state(GameState::Playing)),
                    update_particles,
                    update_gold_hud_text,
                    update_gold_display_text,
                    animate_hud_punch,
                    update_depth_hud,
                    update_lives_hud,
                ),
            )
            // PostUpdate so it runs after camera_follow each frame — the HUD tracks the
            // camera's finalized position without a 1-frame lag.
            .add_systems(PostUpdate, follow_hud_to_camera.after(crate::camera_follow))
            .add_systems(OnEnter(GameState::Victory), spawn_victory_ui);
    }
}

fn follow_hud_to_camera(
    windows: Query<&Window>,
    cameras: Query<
        (&Transform, &Projection),
        (
            With<MainCamera>,
            Without<GoldHudText>,
            Without<DepthHudText>,
            Without<LivesDot>,
        ),
    >,
    mut gold_huds: Query<
        &mut Transform,
        (With<GoldHudText>, Without<DepthHudText>, Without<LivesDot>),
    >,
    mut depth_huds: Query<
        &mut Transform,
        (With<DepthHudText>, Without<GoldHudText>, Without<LivesDot>),
    >,
    mut lives_dots: Query<
        (&LivesDot, &mut Transform),
        (Without<GoldHudText>, Without<DepthHudText>),
    >,
) {
    let Ok(window) = windows.single() else {
        return;
    };
    let Ok((cam_tf, proj)) = cameras.single() else {
        return;
    };
    let scale = match proj {
        Projection::Orthographic(o) => o.scale,
        _ => 1.0,
    };
    // Cap the half-extents so the HUD stays near the game area even at large
    // window sizes (see HUD_CAM_HALF_W/H for rationale).
    let half_w = (window.width() * scale * 0.5).min(HUD_CAM_HALF_W);
    let half_h = (window.height() * scale * 0.5).min(HUD_CAM_HALF_H);
    let x = cam_tf.translation.x - half_w + HUD_WORLD_INSET_X;
    let y_top = cam_tf.translation.y + half_h - HUD_WORLD_INSET_Y;
    // Lives row sits at the very top; gold + depth shift down to make room.
    let gold_y = y_top - LIVES_ROW_OFFSET_Y;
    for mut tf in &mut gold_huds {
        tf.translation.x = x;
        tf.translation.y = gold_y;
    }
    for mut tf in &mut depth_huds {
        tf.translation.x = x;
        tf.translation.y = gold_y - HUD_DEPTH_OFFSET_Y;
    }
    for (dot, mut tf) in &mut lives_dots {
        tf.translation.x = x + (dot.index as f32) * LIVES_DOT_SPACING;
        tf.translation.y = y_top;
    }
}

fn update_depth_hud(
    players: Query<&Player>,
    mut texts: Query<&mut Text2d, With<DepthHudText>>,
) {
    let Ok(player) = players.single() else {
        return;
    };
    let depth = depth_at(player.grid_pos);
    for mut text in &mut texts {
        text.0 = format!("D · {}", depth);
    }
}

fn spawn_gold_hud(mut commands: Commands, font: Res<PixelFont>) {
    // World-space HUD (Text2d), anchored to camera viewport top-left by
    // follow_hud_to_camera. World space (rather than UI Node) keeps the gold
    // particles' target in the same coordinate space as the text.
    commands.spawn((
        GoldHudText,
        GoldHudPunch::default(),
        Text2d::new(format!("0 / {}", crate::DRAFT_THRESHOLDS[0])),
        TextFont {
            font: font.0.clone(),
            font_size: HUD_FONT_PX,
            ..default()
        },
        TextColor(palette::accent()),
        Anchor::TOP_LEFT,
        Transform::from_xyz(0.0, 0.0, 10.0).with_scale(Vec3::splat(HUD_WORLD_PER_PX)),
    ));
    // Depth counter sits below the gold counter.
    commands.spawn((
        DepthHudText,
        Text2d::new("D · 0"),
        TextFont {
            font: font.0.clone(),
            font_size: HUD_DEPTH_FONT_PX,
            ..default()
        },
        TextColor(palette::mid().with_alpha(0.8)),
        Anchor::TOP_LEFT,
        Transform::from_xyz(0.0, 0.0, 10.0).with_scale(Vec3::splat(HUD_WORLD_PER_PX)),
    ));
}

fn spawn_lives_hud(mut commands: Commands, lives: Res<PlayerLives>) {
    // One dot per max-life slot, anchored TOP_LEFT so (x, y) is the dot's
    // top-left corner — follow_hud_to_camera lays them out left-to-right from
    // the HUD origin.
    for i in 0..lives.max {
        commands.spawn((
            LivesDot { index: i },
            Sprite::from_color(palette::accent(), Vec2::splat(LIVES_DOT_SIZE)),
            Anchor::TOP_LEFT,
            Transform::from_xyz(0.0, 0.0, 10.0),
        ));
    }
}

// Filled dots glow ACCENT; empty dots fade to low-alpha MID so the miner can
// still count total slots even after taking hits.
fn update_lives_hud(
    lives: Res<PlayerLives>,
    mut dots: Query<(&LivesDot, &mut Sprite)>,
) {
    if !lives.is_changed() {
        return;
    }
    for (dot, mut sprite) in &mut dots {
        sprite.color = if dot.index < lives.current {
            palette::accent()
        } else {
            palette::mid().with_alpha(0.2)
        };
    }
}

fn init_ore_total(map: Res<GameMap>, mut stats: ResMut<OreStats>) {
    let mut total = 0u32;
    for y in 0..MAP_HEIGHT {
        for x in 0..MAP_WIDTH {
            if matches!(map.get(x, y), Some(TileKind::Ore)) {
                total += 1;
            }
        }
    }
    stats.total = total;
    stats.mined = 0;
}

fn spawn_particles_on_mine(
    mut messages: MessageReader<OreMined>,
    mut commands: Commands,
    mut stats: ResMut<OreStats>,
    mut next_state: ResMut<NextState<GameState>>,
) {
    for msg in messages.read() {
        let count = msg.particles.max(1) as usize;
        let jitter = (msg.world_pos.x + msg.world_pos.y) * 0.13;
        // Gold ore particles get a warm tint so the endgame payout reads as special —
        // regular / rich ore keep the palette MID for consistency with the sprite atlas
        // (the 1/2/3 red-dot tiers already communicate rank visually).
        let color = if msg.is_gold {
            Color::srgb(1.0, 0.82, 0.32)
        } else {
            palette::mid()
        };
        let volume = if msg.is_gold {
            SCORE_VOLUME_GOLD
        } else {
            SCORE_VOLUME
        };
        for i in 0..count {
            let angle = (i as f32) * std::f32::consts::TAU / (count as f32) + jitter;
            let vel = Vec2::new(angle.cos(), angle.sin()) * PARTICLE_INITIAL_BURST;
            let launch_delay =
                PARTICLE_BURST_DURATION + (i as f32) * PARTICLE_STAGGER;
            let pitch = SCORE_PITCH_BASE + (i as f32) * SCORE_PITCH_STEP;
            commands.spawn((
                GoldParticle {
                    vel,
                    age: 0.0,
                    launch_delay,
                    pitch,
                    volume,
                },
                Sprite::from_color(color, Vec2::splat(PARTICLE_SIZE)),
                Transform::from_xyz(msg.world_pos.x, msg.world_pos.y, PARTICLE_Z),
            ));
        }
        stats.mined += 1;
        // Victory triggers only when the miner pulls GoldOre — the point of a run.
        if msg.is_gold {
            next_state.set(GameState::Victory);
        }
    }
}

fn update_particles(
    time: Res<Time>,
    mut commands: Commands,
    cameras: Query<(&Transform, &Projection), (With<MainCamera>, Without<GoldParticle>)>,
    windows: Query<&Window>,
    mut particles: Query<(Entity, &mut GoldParticle, &mut Transform), Without<MainCamera>>,
    mut gold: ResMut<Gold>,
    mut huds: Query<&mut GoldHudPunch, With<GoldHudText>>,
    mut sfx: MessageWriter<PlaySfx>,
) {
    let Ok(window) = windows.single() else {
        return;
    };
    let Ok((cam_tf, proj)) = cameras.single() else {
        return;
    };
    let scale = match proj {
        Projection::Orthographic(o) => o.scale,
        _ => 1.0,
    };
    let half_w = (window.width() * scale * 0.5).min(HUD_CAM_HALF_W);
    let half_h = (window.height() * scale * 0.5).min(HUD_CAM_HALF_H);
    // Must mirror follow_hud_to_camera exactly so particles land on the HUD text.
    // Gold sits one row below the lives pips, so subtract LIVES_ROW_OFFSET_Y.
    let target = Vec2::new(
        cam_tf.translation.x - half_w + HUD_WORLD_INSET_X,
        cam_tf.translation.y + half_h - HUD_WORLD_INSET_Y - LIVES_ROW_OFFSET_Y,
    );
    let dt = time.delta_secs();

    for (entity, mut p, mut tf) in &mut particles {
        p.age += dt;
        let pos = Vec2::new(tf.translation.x, tf.translation.y);

        if p.age < p.launch_delay {
            let drag = (1.0 - PARTICLE_BURST_DRAG * dt).max(0.0);
            p.vel *= drag;
            let new_pos = pos + p.vel * dt;
            tf.translation.x = new_pos.x;
            tf.translation.y = new_pos.y;
            continue;
        }

        let to_target = target - pos;
        let dist = to_target.length();
        let eff_age = p.age - p.launch_delay;
        let progress = (eff_age / PARTICLE_FLIGHT_MAX).clamp(0.0, 1.0);
        let desired_speed = 80.0 + 280.0 * progress;
        let desired_vel = if dist > 0.001 {
            (to_target / dist) * desired_speed
        } else {
            Vec2::ZERO
        };
        let homing_t = (PARTICLE_HOMING_RATE * dt).clamp(0.0, 1.0);
        p.vel = p.vel.lerp(desired_vel, homing_t);

        let new_pos = pos + p.vel * dt;
        tf.translation.x = new_pos.x;
        tf.translation.y = new_pos.y;

        if dist < PARTICLE_ARRIVAL_DIST || eff_age > PARTICLE_FLIGHT_MAX {
            commands.entity(entity).despawn();
            gold.0 += 1;
            if let Ok(mut punch) = huds.single_mut() {
                punch.timer.reset();
            }
            sfx.write(
                PlaySfx::new(SfxKind::GainScore)
                    .with_speed(p.pitch)
                    .with_volume(p.volume),
            );
        }
    }
}

fn update_gold_hud_text(
    gold: Res<Gold>,
    progress: Res<crate::RunGoldProgress>,
    mut texts: Query<&mut Text2d, With<GoldHudText>>,
) {
    if !gold.is_changed() && !progress.is_changed() {
        return;
    }
    let label = match crate::DRAFT_THRESHOLDS.get(progress.next_idx) {
        Some(next) => format!("{} / {}", gold.0, next),
        None => format!("{}", gold.0),
    };
    for mut text in &mut texts {
        text.0 = label.clone();
    }
}

fn update_gold_display_text(
    gold: Res<Gold>,
    mut texts: Query<&mut Text, (With<GoldDisplayText>, Without<GoldHudText>)>,
) {
    for mut text in &mut texts {
        text.0 = format!("{} recovered", gold.0);
    }
}

// Drive the punch effect through Transform.scale instead of font_size — changing
// font_size would force Bevy to re-rasterize the glyph atlas every frame (expensive
// and reintroduces blur). Scaling the Transform just scales the cached sprite.
fn animate_hud_punch(
    time: Res<Time>,
    mut huds: Query<(&mut GoldHudPunch, &mut Transform), With<GoldHudText>>,
) {
    let dt = time.delta();
    for (mut punch, mut tf) in &mut huds {
        if punch.timer.is_finished() {
            tf.scale = Vec3::splat(HUD_WORLD_PER_PX);
            continue;
        }
        punch.timer.tick(dt);
        let progress = punch.timer.fraction();
        let punch_scale = HUD_PUNCH_SCALE + (1.0 - HUD_PUNCH_SCALE) * progress;
        tf.scale = Vec3::splat(HUD_WORLD_PER_PX * punch_scale);
    }
}

fn spawn_victory_ui(mut commands: Commands, font: Res<PixelFont>) {
    commands
        .spawn((
            VictoryUi,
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
            BackgroundColor(palette::mid().with_alpha(0.06)),
        ))
        .with_children(|parent| {
            parent.spawn((
                Text::new("GOLD RECOVERED"),
                TextFont {
                    font: font.0.clone(),
                    font_size: 56.0,
                    ..default()
                },
                TextColor(Color::srgb(1.0, 0.82, 0.32)),
            ));
            parent.spawn((
                GoldDisplayText,
                Text::new("0 recovered"),
                TextFont {
                    font: font.0.clone(),
                    font_size: 24.0,
                    ..default()
                },
                TextColor(palette::mid()),
            ));
            parent.spawn((
                Text::new("any key — to the surface"),
                TextFont {
                    font: font.0.clone(),
                    font_size: 16.0,
                    ..default()
                },
                TextColor(palette::mid().with_alpha(0.6)),
            ));
        });
}
