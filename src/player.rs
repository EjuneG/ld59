use bevy::prelude::*;
use bevy::sprite::Anchor;

use crate::palette;
use crate::tile::{tile_world_pos, FogTarget, GameMap, TileKind, PLAYER_START, TILE_SIZE};
use crate::GameState;

const MOVE_DURATION: f32 = 0.18;
const MINE_DURATION: f32 = 0.5;
const BODY_SIZE: f32 = TILE_SIZE - 4.0;
const EYE_SIZE: f32 = 3.0;
const EYE_OFFSET: f32 = 3.0;
const BAR_WIDTH: f32 = 14.0;
const BAR_HEIGHT: f32 = 2.0;
const BAR_Y: f32 = 10.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Facing {
    Up,
    Down,
    Left,
    Right,
}

impl Facing {
    pub fn delta(self) -> IVec2 {
        match self {
            Self::Up => IVec2::new(0, 1),
            Self::Down => IVec2::new(0, -1),
            Self::Left => IVec2::new(-1, 0),
            Self::Right => IVec2::new(1, 0),
        }
    }

    pub fn eye_offset(self) -> Vec2 {
        match self {
            Self::Up => Vec2::new(0.0, EYE_OFFSET),
            Self::Down => Vec2::new(0.0, -EYE_OFFSET),
            Self::Left => Vec2::new(-EYE_OFFSET, 0.0),
            Self::Right => Vec2::new(EYE_OFFSET, 0.0),
        }
    }
}

pub enum PlayerActivity {
    Idle,
    Moving {
        from: IVec2,
        to: IVec2,
        timer: Timer,
    },
    Mining {
        target: IVec2,
        timer: Timer,
    },
}

#[derive(Component)]
pub struct Player {
    pub grid_pos: IVec2,
    pub facing: Facing,
    pub activity: PlayerActivity,
}

#[derive(Component)]
pub struct FacingEye;

#[derive(Component)]
pub struct MiningBar;

#[derive(Component)]
pub struct OreMarker;

#[derive(Component)]
pub struct VictoryUi;

pub struct PlayerPlugin;

impl Plugin for PlayerPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Startup, spawn_player).add_systems(
            Update,
            (
                (player_input, player_move, player_mine_tick)
                    .chain()
                    .run_if(in_state(GameState::Playing)),
                (update_facing_eye, update_mining_bar),
            ),
        );
    }
}

fn spawn_player(mut commands: Commands) {
    let start = PLAYER_START;
    let start_world = tile_world_pos(start.x, start.y) + Vec3::Z;

    commands
        .spawn((
            Player {
                grid_pos: start,
                facing: Facing::Down,
                activity: PlayerActivity::Idle,
            },
            Sprite::from_color(palette::bg(), Vec2::splat(BODY_SIZE)),
            Transform::from_translation(start_world),
        ))
        .with_children(|parent| {
            parent.spawn((
                FacingEye,
                Sprite::from_color(palette::mid(), Vec2::splat(EYE_SIZE)),
                Transform::from_xyz(0.0, -EYE_OFFSET, 0.1),
            ));
            parent.spawn((
                MiningBar,
                Sprite::from_color(palette::accent(), Vec2::new(0.0, BAR_HEIGHT)),
                Anchor::CENTER_LEFT,
                Transform::from_xyz(-BAR_WIDTH / 2.0, BAR_Y, 0.2),
            ));
        });
}

fn player_input(
    input: Res<ButtonInput<KeyCode>>,
    mut query: Query<&mut Player>,
    map: Res<GameMap>,
) {
    let Ok(mut player) = query.single_mut() else {
        return;
    };

    let dir_held = if input.pressed(KeyCode::KeyW) || input.pressed(KeyCode::ArrowUp) {
        Some(Facing::Up)
    } else if input.pressed(KeyCode::KeyS) || input.pressed(KeyCode::ArrowDown) {
        Some(Facing::Down)
    } else if input.pressed(KeyCode::KeyA) || input.pressed(KeyCode::ArrowLeft) {
        Some(Facing::Left)
    } else if input.pressed(KeyCode::KeyD) || input.pressed(KeyCode::ArrowRight) {
        Some(Facing::Right)
    } else {
        None
    };

    let dir_just_pressed = input.just_pressed(KeyCode::KeyW)
        || input.just_pressed(KeyCode::ArrowUp)
        || input.just_pressed(KeyCode::KeyS)
        || input.just_pressed(KeyCode::ArrowDown)
        || input.just_pressed(KeyCode::KeyA)
        || input.just_pressed(KeyCode::ArrowLeft)
        || input.just_pressed(KeyCode::KeyD)
        || input.just_pressed(KeyCode::ArrowRight);

    if matches!(player.activity, PlayerActivity::Mining { .. }) {
        if dir_just_pressed {
            player.activity = PlayerActivity::Idle;
        }
        return;
    }

    if !matches!(player.activity, PlayerActivity::Idle) {
        return;
    }

    if input.just_pressed(KeyCode::Space) || input.just_pressed(KeyCode::KeyE) {
        let target = player.grid_pos + player.facing.delta();
        if let Some(kind) = map.get(target.x, target.y) {
            if kind.is_mineable() {
                player.activity = PlayerActivity::Mining {
                    target,
                    timer: Timer::from_seconds(MINE_DURATION, TimerMode::Once),
                };
                return;
            }
        }
    }

    if let Some(f) = dir_held {
        player.facing = f;
        let target = player.grid_pos + f.delta();
        if let Some(kind) = map.get(target.x, target.y) {
            if kind.is_passable() {
                player.activity = PlayerActivity::Moving {
                    from: player.grid_pos,
                    to: target,
                    timer: Timer::from_seconds(MOVE_DURATION, TimerMode::Once),
                };
            }
        }
    }
}

fn player_move(time: Res<Time>, mut query: Query<(&mut Player, &mut Transform)>) {
    let Ok((mut player, mut transform)) = query.single_mut() else {
        return;
    };

    let (new_pos, completed) = match &mut player.activity {
        PlayerActivity::Moving { from, to, timer } => {
            timer.tick(time.delta());
            let from_val = *from;
            let to_val = *to;
            let dur = timer.duration().as_secs_f32();
            let t = if dur > 0.0 {
                (timer.elapsed_secs() / dur).clamp(0.0, 1.0)
            } else {
                1.0
            };
            let from_world = tile_world_pos(from_val.x, from_val.y);
            let to_world = tile_world_pos(to_val.x, to_val.y);
            let pos = from_world.lerp(to_world, t);
            transform.translation.x = pos.x;
            transform.translation.y = pos.y;
            (to_val, timer.is_finished())
        }
        _ => return,
    };

    if completed {
        player.grid_pos = new_pos;
        player.activity = PlayerActivity::Idle;
    }
}

fn player_mine_tick(
    time: Res<Time>,
    mut players: Query<&mut Player>,
    mut map: ResMut<GameMap>,
    mut commands: Commands,
) {
    let Ok(mut player) = players.single_mut() else {
        return;
    };

    let finished_target = match &mut player.activity {
        PlayerActivity::Mining { target, timer } => {
            timer.tick(time.delta());
            if timer.is_finished() {
                Some(*target)
            } else {
                None
            }
        }
        _ => None,
    };

    if let Some(target) = finished_target {
        if let Some(kind) = map.get(target.x, target.y) {
            if kind.is_mineable() {
                map.set(target.x, target.y, TileKind::Floor);
                if kind == TileKind::Ore {
                    let pos = tile_world_pos(target.x, target.y);
                    commands.spawn((
                        OreMarker,
                        Sprite::from_color(palette::accent(), Vec2::splat(8.0)),
                        FogTarget {
                            base_color: palette::accent(),
                        },
                        Transform::from_translation(pos + Vec3::new(0.0, 0.0, 0.5)),
                    ));
                    spawn_victory_ui(&mut commands);
                    info!("SIGNAL LOCKED! ore mined at {:?}", target);
                }
            }
        }
        player.activity = PlayerActivity::Idle;
    }
}

fn spawn_victory_ui(commands: &mut Commands) {
    commands
        .spawn((
            VictoryUi,
            Node {
                position_type: PositionType::Absolute,
                width: Val::Percent(100.0),
                top: Val::Percent(18.0),
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::Center,
                row_gap: Val::Px(8.0),
                ..default()
            },
        ))
        .with_children(|parent| {
            parent.spawn((
                Text::new("SIGNAL LOCKED"),
                TextFont {
                    font_size: 56.0,
                    ..default()
                },
                TextColor(palette::accent()),
            ));
            parent.spawn((
                Text::new("// ore recovered"),
                TextFont {
                    font_size: 20.0,
                    ..default()
                },
                TextColor(palette::mid()),
            ));
        });
}

fn update_facing_eye(
    players: Query<(&Player, &Children)>,
    mut eyes: Query<&mut Transform, With<FacingEye>>,
) {
    for (player, children) in &players {
        for child in children.iter() {
            if let Ok(mut tf) = eyes.get_mut(child) {
                let offset = player.facing.eye_offset();
                tf.translation.x = offset.x;
                tf.translation.y = offset.y;
            }
        }
    }
}

fn update_mining_bar(
    players: Query<(&Player, &Children)>,
    mut bars: Query<&mut Sprite, With<MiningBar>>,
) {
    for (player, children) in &players {
        let width = match &player.activity {
            PlayerActivity::Mining { timer, .. } => {
                let dur = timer.duration().as_secs_f32();
                let progress = if dur > 0.0 {
                    (timer.elapsed_secs() / dur).clamp(0.0, 1.0)
                } else {
                    1.0
                };
                BAR_WIDTH * progress
            }
            _ => 0.0,
        };
        for child in children.iter() {
            if let Ok(mut sprite) = bars.get_mut(child) {
                if let Some(size) = &mut sprite.custom_size {
                    size.x = width;
                }
            }
        }
    }
}
