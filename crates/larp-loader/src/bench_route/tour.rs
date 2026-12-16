//! Multi-stop streaming tour (`tour`) and continuous camera-pan (`spin`)
//! benchmark routes.
//!
//! Uses `START_PLAYER_TELEPORT` + `HAS_COLLISION_LOADED_AROUND_ENTITY` to move
//! cleanly between stops, settles streaming at each stop, and performs a
//! stall-clamped smooth 360-degree camera pan via `_0x9DE5429C2D9AB686`
//! (`rate = 1.0` so temporal upscalers keep their motion history).

use std::time::Instant;

use super::bench_core::{self as bench, Route, RouteState};

use super::flight::{Arrival, Teleport, has_collision_loaded, is_player_teleport_active, stop_player_teleport};
use super::{RouteError, SET_CAM_RELATIVE_3ARG, Step, call, f, freeze, player};

pub(super) const TOUR_TEXT: &str = include_str!("routes/tour.txt");
pub(super) const SPIN_TEXT: &str = include_str!("routes/spin.txt");

/// One full 360-degree camera pan at default speed.
pub(super) const SPIN_TURN_MS: u32 = 11_300;
/// Duration of the dedicated single-stop `spin` benchmark (~5.3 full turns).
pub(super) const SPIN_BENCH_MS: u32 = 60_000;
/// Cap per-frame pan advance so a long frame never skips camera angles.
const PAN_STEP_MOST_US: u64 = 50_000;
/// Slight downward pitch matching normal third-person framing.
const AIM_PITCH: f32 = -0.1;
/// Minimum and maximum settle wait at each stop before panning.
const LOAD_LEAST_MS: u64 = 2_000;
const LOAD_MOST_MS: u64 = 20_000;

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Height {
    Feet(f32),
    Air(Option<f32>),
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Stop {
    pub(super) name: String,
    pub(super) x: f32,
    pub(super) y: f32,
    pub(super) z: Height,
    pub(super) heading: Option<f32>,
    pub(super) dwell: u32,
}

fn number(s: &str, what: &str) -> Result<f32, String> {
    s.trim()
        .parse::<f32>()
        .ok()
        .filter(|v| v.is_finite())
        .ok_or_else(|| format!("{what} `{s}` is not a number"))
}

fn height(s: &str) -> Result<Height, String> {
    let s = s.trim();
    match s.strip_prefix("air") {
        Some("") => Ok(Height::Air(None)),
        Some(h) => Ok(Height::Air(Some(number(
            h.trim_start_matches(':'),
            "air height",
        )?))),
        None => Ok(Height::Feet(number(s, "z")?)),
    }
}

fn parse_heading(s: &str) -> Result<Option<f32>, String> {
    if s.trim() == "-" {
        Ok(None)
    } else {
        number(s, "heading").map(Some)
    }
}

pub(super) fn parse_tour(text: &str) -> Result<Vec<Stop>, String> {
    let mut stops = Vec::new();
    for (n, line) in text.lines().enumerate() {
        let line = line.split('#').next().unwrap_or_default();
        let words: Vec<&str> = line.split_whitespace().collect();
        if words.is_empty() {
            continue;
        }
        let at = |e: String| format!("line {}: {e}", n + 1);
        if !(4..=6).contains(&words.len()) {
            return Err(at(format!(
                "{} words; want name x y z [heading|- [dwell]]",
                words.len()
            )));
        }
        let dwell = match words.get(5) {
            None => 150,
            Some(d) => d
                .parse::<u32>()
                .map_err(|e| at(format!("dwell `{d}` is not a count of ticks: {e}")))?,
        };
        stops.push(Stop {
            name: words[0].into(),
            x: number(words[1], "x").map_err(at)?,
            y: number(words[2], "y").map_err(at)?,
            z: height(words[3]).map_err(at)?,
            heading: words
                .get(4)
                .map(|h| parse_heading(h))
                .transpose()
                .map_err(at)?
                .flatten(),
            dwell,
        });
    }
    if stops.is_empty() {
        return Err("no stops".into());
    }
    Ok(stops)
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Pan {
    rate: f64,
    goal: f64,
    turned: f64,
    last: Instant,
    frames: u32,
    step_most_us: u64,
}

impl Pan {
    fn new(spin_ms: u32, now: Instant) -> Self {
        let rate = std::f64::consts::TAU / (f64::from(SPIN_TURN_MS) * 1_000.0);
        let goal = rate * f64::from(spin_ms) * 1_000.0;
        Self {
            rate,
            goal,
            turned: 0.0,
            last: now,
            frames: 0,
            step_most_us: 0,
        }
    }

    fn done(&self) -> bool {
        self.turned >= self.goal
    }

    fn step(&mut self, now: Instant) -> f32 {
        let dt_us = now.duration_since(self.last).as_micros().min(u128::from(u64::MAX)) as u64;
        self.last = now;
        self.frames += 1;
        self.step_most_us = self.step_most_us.max(dt_us);
        self.turned = (self.turned + self.rate * dt_us.min(PAN_STEP_MOST_US) as f64).min(self.goal);
        self.heading()
    }

    fn heading(&self) -> f32 {
        use std::f64::consts::{PI, TAU};
        let a = (-self.turned).rem_euclid(TAU);
        (if a > PI { a - TAU } else { a }) as f32
    }
}

fn cam_relative(heading: f32, pitch: f32, rate: f32) -> Step<()> {
    call(SET_CAM_RELATIVE_3ARG, &[f(heading), f(pitch), f(rate)]).map(drop)
}

enum TourPhase {
    Place(usize),
    Teleport { stop: usize, tp: Teleport },
    Load { stop: usize, since: Instant },
    Pan { stop: usize, pan: Pan, started: Instant },
    Done,
}

pub(super) struct TourRunner {
    route_name: &'static str,
    stops: Vec<Stop>,
    spin_ms: u32,
    started_clock: bool,
    phase: TourPhase,
}

impl TourRunner {
    pub(super) fn from_route(route: Route, source: &str) -> Result<Self, String> {
        let stops = parse_tour(source)?;
        let spin_ms = match route {
            Route::Spin => SPIN_BENCH_MS,
            _ => SPIN_TURN_MS,
        };
        Ok(Self {
            route_name: route.name(),
            stops,
            spin_ms,
            started_clock: false,
            phase: TourPhase::Done,
        })
    }

    pub(super) fn begin_setup(&mut self) -> Step<()> {
        tracing::info!(
            route = self.route_name,
            stops = self.stops.len(),
            spin_ms = self.spin_ms,
            "bench route: {}: starting {} stop(s)",
            self.route_name,
            self.stops.len()
        );
        self.phase = TourPhase::Place(0);
        Ok(())
    }

    /// Advances the tour by one game frame. Returns `Ok(true)` once completed.
    pub(super) fn step(&mut self) -> Step<bool> {
        let phase = std::mem::replace(&mut self.phase, TourPhase::Done);
        match phase {
            TourPhase::Place(i) => {
                let Some(stop) = self.stops.get(i) else {
                    self.finish_tour()?;
                    return Ok(true);
                };
                let z = match stop.z {
                    Height::Feet(z) => z,
                    Height::Air(Some(z)) => z,
                    Height::Air(None) => 200.0,
                };
                let me = player()?;
                freeze(me, false)?;
                let heading = stop.heading.unwrap_or(0.0).to_radians();
                let tp = Teleport::start([stop.x, stop.y, z], heading)?;
                tracing::info!(
                    "bench route: {}: stop {}/{} {}: teleporting to ({:.1}, {:.1}, {:.1})",
                    self.route_name,
                    i + 1,
                    self.stops.len(),
                    stop.name,
                    stop.x,
                    stop.y,
                    z
                );
                self.phase = TourPhase::Teleport { stop: i, tp };
            }
            TourPhase::Teleport { stop: i, mut tp } => match tp.step(false)? {
                Arrival::Under => {
                    self.phase = TourPhase::Teleport { stop: i, tp };
                }
                Arrival::There { at } => {
                    let me = player()?;
                    freeze(me, true)?;
                    cam_relative(0.0, AIM_PITCH, 0.0)?;
                    tracing::info!(
                        "bench route: {}: stop {}/{} {}: arrived after {} ticks at ({:.1}, {:.1}, {:.1}); settling collision",
                        self.route_name,
                        i + 1,
                        self.stops.len(),
                        self.stops[i].name,
                        tp.waited,
                        at[0],
                        at[1],
                        at[2]
                    );
                    self.phase = TourPhase::Load {
                        stop: i,
                        since: Instant::now(),
                    };
                }
                Arrival::Not(at) => {
                    return Err(RouteError::Failed(format!(
                        "{}: stop {}/{} {} teleport timed out at ({:.1}, {:.1}, {:.1})",
                        self.route_name,
                        i + 1,
                        self.stops.len(),
                        self.stops[i].name,
                        at[0],
                        at[1],
                        at[2]
                    )));
                }
            },
            TourPhase::Load { stop: i, since } => {
                let me = player()?;
                let elapsed_ms = since.elapsed().as_millis() as u64;
                let ready = (elapsed_ms >= LOAD_LEAST_MS && has_collision_loaded(me)?)
                    || elapsed_ms >= LOAD_MOST_MS;
                if !ready {
                    self.phase = TourPhase::Load { stop: i, since };
                    return Ok(false);
                }
                if !self.started_clock {
                    bench::set_route_window(0.0, None);
                    if !bench::try_start_route() {
                        return Err(RouteError::Failed(
                            "the benchmark route state changed before start".into(),
                        ));
                    }
                    self.started_clock = true;
                    tracing::info!(
                        "bench route: {}: start (stops={}, spin_ms={})",
                        self.route_name,
                        self.stops.len(),
                        self.spin_ms
                    );
                }
                let now = Instant::now();
                tracing::info!(
                    "bench route: {}: stop {}/{} {}: loaded in {} ms; panning {} ms",
                    self.route_name,
                    i + 1,
                    self.stops.len(),
                    self.stops[i].name,
                    elapsed_ms,
                    self.spin_ms
                );
                self.phase = TourPhase::Pan {
                    stop: i,
                    pan: Pan::new(self.spin_ms, now),
                    started: now,
                };
            }
            TourPhase::Pan {
                stop: i,
                mut pan,
                started,
            } => {
                let heading = pan.step(Instant::now());
                cam_relative(heading, AIM_PITCH, 1.0)?;
                if pan.done() {
                    tracing::info!(
                        "bench route: {}: stop {}/{} {}: pan done ({:.1} deg in {} ms, {} frames, longest_step={} ms)",
                        self.route_name,
                        i + 1,
                        self.stops.len(),
                        self.stops[i].name,
                        pan.turned.to_degrees(),
                        started.elapsed().as_millis(),
                        pan.frames,
                        pan.step_most_us / 1000
                    );
                    if i + 1 < self.stops.len() {
                        self.phase = TourPhase::Place(i + 1);
                    } else {
                        self.finish_tour()?;
                        return Ok(true);
                    }
                } else {
                    self.phase = TourPhase::Pan {
                        stop: i,
                        pan,
                        started,
                    };
                }
            }
            TourPhase::Done => return Ok(true),
        }
        Ok(false)
    }

    pub(super) fn cleanup(&mut self) {
        self.phase = TourPhase::Done;
        if is_player_teleport_active().unwrap_or(false) {
            let _ = stop_player_teleport();
        }
        if let Ok(me) = player()
            && me.valid()
        {
            let _ = freeze(me, false);
        }
    }

    fn finish_tour(&mut self) -> Step<()> {
        let me = player()?;
        if me.valid() {
            freeze(me, false)?;
        }
        tracing::info!(
            "bench route: {}: completed ({} stop(s))",
            self.route_name,
            self.stops.len()
        );
        bench::set_route_state(RouteState::Completed);
        self.phase = TourPhase::Done;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[test]
    fn embedded_tour_and_spin_routes_parse() {
        let tour = parse_tour(TOUR_TEXT).expect("tour parses");
        assert_eq!(tour.len(), 7);
        assert_eq!(tour[0].name, "busydowntown");
        assert_eq!(tour[6].name, "yhotelentrance");
        let spin = parse_tour(SPIN_TEXT).expect("spin parses");
        assert_eq!(spin.len(), 1);
        assert_eq!(spin[0].name, "busydowntown");
    }

    #[test]
    fn pan_clamps_long_frames_and_finishes_full_turn() {
        let t0 = Instant::now();
        let mut pan = Pan::new(SPIN_TURN_MS, t0);
        // Simulate a 500 ms stall: must advance by at most PAN_STEP_MOST_US (50 ms).
        let _ = pan.step(t0 + Duration::from_millis(500));
        let expected_deg = 360.0 * (50.0 / f64::from(SPIN_TURN_MS));
        assert!(
            (pan.turned.to_degrees() - expected_deg).abs() < 0.05,
            "turned_deg={}",
            pan.turned.to_degrees()
        );
        assert!(!pan.done());
        // Step in 20 ms ticks until complete.
        let mut t = t0 + Duration::from_millis(500);
        while !pan.done() {
            t += Duration::from_millis(20);
            let h = pan.step(t);
            assert!(h >= -std::f32::consts::PI - 1e-4 && h <= std::f32::consts::PI + 1e-4);
        }
        assert!((pan.turned.to_degrees() - 360.0).abs() < 0.05);
    }
}
