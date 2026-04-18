use bevy::prelude::*;

mod enemy;
mod palette;
mod player;
mod signal;
mod tile;

use enemy::{spawn_all_enemies, Enemy, EnemyPlugin};
use player::{Facing, OreMarker, Player, PlayerActivity, PlayerPlugin, VictoryUi};
use signal::{Pulse, SignalPlugin};
use tile::{tile_world_pos, GameMap, TilePlugin, MAP_HEIGHT, MAP_WIDTH, PLAYER_START, TILE_SIZE};

const CAMERA_FOLLOW_SPEED: f32 = 15.0;
const COLLISION_RADIUS: f32 = TILE_SIZE * 0.5;

#[derive(Component)]
struct MainCamera;

#[derive(Component)]
struct GameOverUi;

#[derive(States, Default, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GameState {
    #[default]
    Playing,
    GameOver,
}

fn main() {
    App::new()
        .add_plugins(
            DefaultPlugins
                .set(WindowPlugin {
                    primary_window: Some(Window {
                        title: "LD59 · Signal".to_string(),
                        resolution: (1280u32, 720u32).into(),
                        ..default()
                    }),
                    ..default()
                })
                .set(ImagePlugin::default_nearest()),
        )
        .add_plugins((TilePlugin, PlayerPlugin, EnemyPlugin, SignalPlugin))
        .init_state::<GameState>()
        .insert_resource(ClearColor(palette::bg()))
        .add_systems(Startup, setup)
        .add_systems(
            Update,
            (
                detect_game_over.run_if(in_state(GameState::Playing)),
                restart_on_r.run_if(in_state(GameState::GameOver)),
            ),
        )
        .add_systems(OnEnter(GameState::GameOver), spawn_game_over_ui)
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

fn detect_game_over(
    players: Query<&Transform, (With<Player>, Without<Enemy>)>,
    enemies: Query<&Transform, (With<Enemy>, Without<Player>)>,
    mut next_state: ResMut<NextState<GameState>>,
) {
    let Ok(player_tf) = players.single() else {
        return;
    };
    let pp = Vec2::new(player_tf.translation.x, player_tf.translation.y);
    for enemy_tf in &enemies {
        let ep = Vec2::new(enemy_tf.translation.x, enemy_tf.translation.y);
        if pp.distance(ep) < COLLISION_RADIUS {
            next_state.set(GameState::GameOver);
            return;
        }
    }
}

fn spawn_game_over_ui(mut commands: Commands) {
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
            BackgroundColor(palette::accent().with_alpha(0.18)),
        ))
        .with_children(|parent| {
            parent.spawn((
                Text::new("SIGNAL LOST"),
                TextFont {
                    font_size: 72.0,
                    ..default()
                },
                TextColor(palette::accent()),
            ));
            parent.spawn((
                Text::new("// the dark closes in"),
                TextFont {
                    font_size: 22.0,
                    ..default()
                },
                TextColor(palette::mid()),
            ));
            parent.spawn((
                Text::new("press R to retry"),
                TextFont {
                    font_size: 18.0,
                    ..default()
                },
                TextColor(palette::mid().with_alpha(0.6)),
            ));
        });
}

fn restart_on_r(
    input: Res<ButtonInput<KeyCode>>,
    mut commands: Commands,
    mut next_state: ResMut<NextState<GameState>>,
    mut map: ResMut<GameMap>,
    mut players: Query<(&mut Player, &mut Transform), Without<Enemy>>,
    enemies: Query<Entity, With<Enemy>>,
    pulses: Query<Entity, With<Pulse>>,
    ore_markers: Query<Entity, With<OreMarker>>,
    victory_ui: Query<Entity, With<VictoryUi>>,
    game_over_ui: Query<Entity, With<GameOverUi>>,
) {
    if !input.just_pressed(KeyCode::KeyR) {
        return;
    }

    *map = GameMap::new();

    if let Ok((mut player, mut tf)) = players.single_mut() {
        player.grid_pos = PLAYER_START;
        player.facing = Facing::Down;
        player.activity = PlayerActivity::Idle;
        let p = tile_world_pos(PLAYER_START.x, PLAYER_START.y);
        tf.translation.x = p.x;
        tf.translation.y = p.y;
    }

    for e in &enemies {
        commands.entity(e).despawn();
    }
    for e in &pulses {
        commands.entity(e).despawn();
    }
    for e in &ore_markers {
        commands.entity(e).despawn();
    }
    for e in &victory_ui {
        commands.entity(e).despawn();
    }
    for e in &game_over_ui {
        commands.entity(e).despawn();
    }

    spawn_all_enemies(&mut commands);
    next_state.set(GameState::Playing);
}

fn camera_follow(
    time: Res<Time>,
    windows: Query<&Window>,
    players: Query<&Transform, (With<Player>, Without<MainCamera>)>,
    mut cameras: Query<(&mut Transform, &Projection), With<MainCamera>>,
) {
    let Ok(window) = windows.single() else {
        return;
    };
    let Ok(player_tf) = players.single() else {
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

    let raw_target = Vec2::new(player_tf.translation.x, player_tf.translation.y);
    let target = Vec2::new(
        raw_target.x.clamp(-clamp_x, clamp_x),
        raw_target.y.clamp(-clamp_y, clamp_y),
    );

    let cur = Vec2::new(cam_tf.translation.x, cam_tf.translation.y);
    let t = (CAMERA_FOLLOW_SPEED * time.delta_secs()).clamp(0.0, 1.0);
    let next = cur.lerp(target, t);
    cam_tf.translation.x = next.x.round();
    cam_tf.translation.y = next.y.round();
}
