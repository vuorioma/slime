//! Flying through the model with the keyboard, while the mouse is locked and turns
//! the camera.
use crate::gpu::Camera;
use std::time::{Duration, Instant};
use winit::keyboard::KeyCode;

/// The longest time that one picture moves the camera for. Slower ones would make it jump.
const LONGEST: Duration = Duration::from_millis(250);
/// How many times faster it is with Shift.
const HURRY: f32 = 4.0;
/// Units a second.
const SLOWEST: f32 = 0.01;
const FASTEST: f32 = 1000.0;

pub struct Flight {
    /// The keys that are down, of those that move the camera.
    held: Vec<KeyCode>,
    /// When it last moved.
    last: Instant,
}

impl Flight {
    pub fn new() -> Self {
        Self {
            held: Vec::new(),
            last: Instant::now(),
        }
    }

    /// Takes a key that went down or up. Says whether it is one for flying.
    pub fn key(&mut self, key: KeyCode, down: bool) -> bool {
        use KeyCode::*;
        if !matches!(key, KeyW | KeyA | KeyS | KeyD | ShiftLeft | ShiftRight) {
            return false;
        }
        if !self.moves() {
            self.last = Instant::now();
        }
        self.held.retain(|held| *held != key);
        if down {
            self.held.push(key);
        }
        true
    }

    /// How far to go ahead and to the right, from -1 to 1.
    fn way(&self) -> [f32; 2] {
        let along = |more, less| {
            self.held.contains(&more) as i8 as f32 - self.held.contains(&less) as i8 as f32
        };
        let way = [along(KeyCode::KeyW, KeyCode::KeyS), along(KeyCode::KeyD, KeyCode::KeyA)];
        // Not faster at a slant.
        let long = way[0].hypot(way[1]).max(1.0);
        way.map(|part| part / long)
    }

    pub fn moves(&self) -> bool {
        self.way() != [0.0; 2]
    }

    /// Moves the camera for the time since the last call, at `speed` units a second.
    pub fn go(&mut self, camera: &mut Camera, speed: f32) {
        let now = Instant::now();
        let time = (now - self.last).min(LONGEST).as_secs_f32();
        self.last = now;
        let shift = [KeyCode::ShiftLeft, KeyCode::ShiftRight];
        let hurry = if shift.iter().any(|key| self.held.contains(key)) {
            HURRY
        } else {
            1.0
        };
        let [ahead, right] = self.way().map(|part| part * speed * hurry * time);
        camera.walk(ahead, right);
    }
}

/// The speed after the wheel turned by so many notches.
pub fn faster(speed: f32, notches: f32) -> f32 {
    (speed * 1.2f32.powf(notches)).clamp(SLOWEST, FASTEST)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_move_until_they_come_up() {
        let mut flight = Flight::new();
        assert!(!flight.moves() && !flight.key(KeyCode::KeyR, true));
        assert!(flight.key(KeyCode::KeyW, true) && flight.key(KeyCode::KeyW, true));
        assert_eq!(flight.way(), [1.0, 0.0]);
        flight.key(KeyCode::KeyD, true);
        let [ahead, right] = flight.way();
        assert!((ahead.hypot(right) - 1.0).abs() < 1e-6 && ahead == right);
        // Both ways at once is none.
        flight.key(KeyCode::KeyA, true);
        flight.key(KeyCode::KeyS, true);
        assert!(!flight.moves());
        for key in [KeyCode::KeyW, KeyCode::KeyD, KeyCode::KeyS] {
            flight.key(key, false);
        }
        assert_eq!(flight.way(), [0.0, -1.0]);
        flight.key(KeyCode::KeyA, false);
        flight.key(KeyCode::ShiftLeft, true);
        assert!(!flight.moves());
    }

    #[test]
    fn looking_around_leaves_the_eye_in_its_place() {
        let near = |a: [f32; 3], b: [f32; 3]| (0..3).all(|i| (a[i] - b[i]).abs() < 1e-4);
        let mut camera = Camera::default();
        assert!(near(camera.eye(), [0.0, 0.0, -5.0]));
        camera.look(300.0, 200.0);
        assert!(camera.yaw > 0.0 && camera.pitch > 0.0);
        assert!(near(camera.eye(), [0.0, 0.0, -5.0]));
        // To the right and down.
        assert!(camera.target[0] > 0.0 && camera.target[1] < 0.0);
        let mut camera = Camera::default();
        camera.walk(2.0, 1.0);
        assert!(near(camera.eye(), [1.0, 0.0, -3.0]));
    }
}
