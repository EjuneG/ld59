use bevy::prelude::*;
use rand::Rng;

use crate::enemy::Enemy;
use crate::meta::Perks;
use crate::palette;
use crate::player::Player;
use crate::tile::{tile_world_pos, GameMap, TileKind, MAP_HEIGHT, MAP_WIDTH, TILE_SIZE};
use crate::GameState;

const DETECT_RANGE_TILES: f32 = 10.0;
const F_MIN: f32 = 0.12;
const F_MAX: f32 = 3.0;
const FREQ_CURVE_EXP: f32 = 4.0;
const EXPANSION_SPEED: f32 = 50.0;
const MAX_RADIUS: f32 = 100.0;
const PULSE_LIFETIME: f32 = MAX_RADIUS / EXPANSION_SPEED;
const NUM_DOTS: usize = 72;
const DOT_SIZE: f32 = 3.0;
const PULSE_Z: f32 = 0.3;

// Enemy "quirk": when the nearest target is an enemy, each main pulse has
// ECHO_CHANCE to trigger a burst — ECHO_EXTRA additional echoes spaced ECHO_DELAY
// apart. The main-pulse timer PAUSES during the burst so the normal rhythm "holds
// its breath", then the echo plays cleanly, then regular period resumes. Without
// the pause, the burst overlaps with the next scheduled pulse and looks noisy.
const ECHO_CHANCE: f32 = 0.22;
const ECHO_EXTRA: u32 = 1;
const ECHO_DELAY: f32 = 0.35;
// Signal Analyzer perk: amplify the quirk — chance goes way up and echoes become a triple-tap.
const ECHO_CHANCE_ANALYZED: f32 = 0.55;
const ECHO_EXTRA_ANALYZED: u32 = 2;

#[derive(Clone, Copy, PartialEq, Eq)]
enum TargetKind {
    Ore,
    Enemy,
}

#[derive(Resource, Default)]
pub struct SignalState {
    spawn_timer: f32,
    period: f32,
    // Triple-tap burst: how many echo pulses are still queued, and the countdown to the next one.
    pending_echoes: u32,
    echo_timer: f32,
}

#[derive(Component)]
pub struct Pulse {
    pub age: f32,
    pub lifetime: f32,
}

#[derive(Component)]
struct PulseDot {
    angle: f32,
}

pub struct SignalPlugin;

impl Plugin for SignalPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<SignalState>().add_systems(
            Update,
            (
                spawn_pulses.run_if(in_state(GameState::Playing)),
                animate_pulses,
            )
                .chain(),
        );
    }
}

fn find_nearest_target(
    player_world: Vec2,
    map: &GameMap,
    enemy_positions: &[Vec2],
) -> Option<(f32, TargetKind)> {
    let mut nearest: Option<(f32, TargetKind)> = None;
    let mut update = |d: f32, kind: TargetKind| {
        match nearest {
            Some((cur, _)) if cur <= d => {}
            _ => nearest = Some((d, kind)),
        }
    };
    for y in 0..MAP_HEIGHT {
        for x in 0..MAP_WIDTH {
            if matches!(
                map.get(x, y),
                Some(TileKind::Ore | TileKind::RichOre | TileKind::GoldOre)
            ) {
                let ore_pos = tile_world_pos(x, y);
                let d = player_world.distance(Vec2::new(ore_pos.x, ore_pos.y)) / TILE_SIZE;
                update(d, TargetKind::Ore);
            }
        }
    }
    for enemy_pos in enemy_positions {
        let d = player_world.distance(*enemy_pos) / TILE_SIZE;
        update(d, TargetKind::Enemy);
    }
    nearest
}

fn compute_frequency(distance_tiles: f32) -> f32 {
    if distance_tiles > DETECT_RANGE_TILES {
        return 0.0;
    }
    let t = 1.0 - (distance_tiles / DETECT_RANGE_TILES).clamp(0.0, 1.0);
    F_MIN + (F_MAX - F_MIN) * t.powf(FREQ_CURVE_EXP)
}

fn spawn_pulses(
    time: Res<Time>,
    mut state: ResMut<SignalState>,
    players: Query<(&Player, &Transform)>,
    enemies: Query<&Transform, (With<Enemy>, Without<Player>)>,
    map: Res<GameMap>,
    perks: Res<Perks>,
    mut commands: Commands,
) {
    let Ok((_player, player_tf)) = players.single() else {
        return;
    };

    let player_world = Vec2::new(player_tf.translation.x, player_tf.translation.y);
    let enemy_positions: Vec<Vec2> = enemies
        .iter()
        .map(|tf| Vec2::new(tf.translation.x, tf.translation.y))
        .collect();
    let nearest = find_nearest_target(player_world, &map, &enemy_positions);
    let f = nearest.map(|(d, _)| compute_frequency(d)).unwrap_or(0.0);
    state.period = if f > 0.0 { 1.0 / f } else { 0.0 };

    let dt = time.delta_secs();

    // Tick queued echoes first so they can fire in the same frame they hit zero.
    if state.pending_echoes > 0 {
        state.echo_timer -= dt;
        if state.echo_timer <= 0.0 {
            spawn_one_pulse(&mut commands, player_world);
            state.pending_echoes -= 1;
            if state.pending_echoes > 0 {
                state.echo_timer += ECHO_DELAY;
            }
        }
    }

    if state.period <= 0.0 {
        state.spawn_timer = 0.0;
        return;
    }

    // Freeze main pulse during a burst — the signal pauses so the echo stands alone.
    if state.pending_echoes > 0 {
        return;
    }

    state.spawn_timer += dt;
    if state.spawn_timer >= state.period {
        state.spawn_timer -= state.period;
        spawn_one_pulse(&mut commands, player_world);

        // Enemy quirk: maybe queue a double-ping burst after the main pulse.
        // Analyzer perk doubles the burst and triples the chance.
        let (chance, extra) = if perks.analyzer {
            (ECHO_CHANCE_ANALYZED, ECHO_EXTRA_ANALYZED)
        } else {
            (ECHO_CHANCE, ECHO_EXTRA)
        };
        if matches!(nearest, Some((_, TargetKind::Enemy)))
            && rand::thread_rng().gen_range(0.0..1.0) < chance
        {
            state.pending_echoes = extra;
            state.echo_timer = ECHO_DELAY;
        }
    }
}

fn spawn_one_pulse(commands: &mut Commands, player_world: Vec2) {
    let origin = Vec3::new(player_world.x, player_world.y, PULSE_Z);
    commands
        .spawn((
            Pulse {
                age: 0.0,
                lifetime: PULSE_LIFETIME,
            },
            Transform::from_translation(origin),
            Visibility::default(),
        ))
        .with_children(|parent| {
            for i in 0..NUM_DOTS {
                let angle = (i as f32) * std::f32::consts::TAU / (NUM_DOTS as f32);
                parent.spawn((
                    PulseDot { angle },
                    Sprite::from_color(palette::accent(), Vec2::splat(DOT_SIZE)),
                    Transform::from_xyz(0.0, 0.0, 0.0),
                ));
            }
        });
}

fn animate_pulses(
    time: Res<Time>,
    mut pulses: Query<(Entity, &mut Pulse, &Children)>,
    mut dots: Query<(&PulseDot, &mut Transform, &mut Sprite)>,
    mut commands: Commands,
) {
    for (entity, mut pulse, children) in &mut pulses {
        pulse.age += time.delta_secs();
        if pulse.age >= pulse.lifetime {
            commands.entity(entity).despawn();
            continue;
        }

        let t = (pulse.age / pulse.lifetime).clamp(0.0, 1.0);
        let radius = t * MAX_RADIUS;
        let alpha = (1.0 - t).powf(1.5).clamp(0.0, 1.0);

        for child in children.iter() {
            if let Ok((dot, mut tf, mut sprite)) = dots.get_mut(child) {
                tf.translation.x = dot.angle.cos() * radius;
                tf.translation.y = dot.angle.sin() * radius;
                sprite.color = palette::accent().with_alpha(alpha);
            }
        }
    }
}
