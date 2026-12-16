//! route state and fixed routes, from victory-core bench.rs (xmem unstable), trimmed for a one-off vodka city bench
#![allow(dead_code)]
/// Minutes at the start left out of the figures (loading and menus), in
/// runs of at least twice this.
pub const SKIPPED_SECONDS: f64 = 60.0;

/// Seconds at the start of a route left out of its figures: streaming and
/// first-use work, kept out of cross-machine comparisons.
pub const ROUTE_SKIPPED_SECONDS: f64 = 30.0;

/// Whether this process is a benchmark run.
pub fn running() -> bool {
    std::env::var("VICTORY_BENCH").is_ok_and(|v| v == "rt" || v == "nort")
}

/// How long the run lasts: `VICTORY_BENCH_MINUTES`, 5 without it.
pub fn minutes() -> u64 {
    std::env::var("VICTORY_BENCH_MINUTES")
        .ok()
        .and_then(|v| v.trim().parse().ok())
        .filter(|m| (1..=240).contains(m))
        .unwrap_or(5)
}

/// Maximum wait for route ground streaming, before timing starts.
pub fn route_ground_wait_seconds() -> u64 {
    static WAIT: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    *WAIT.get_or_init(|| {
        parse_route_ground_wait(std::env::var("VICTORY_BENCH_GROUND_WAIT").ok().as_deref())
    })
}

fn parse_route_ground_wait(value: Option<&str>) -> u64 {
    value
        .and_then(|v| v.trim().parse::<u64>().ok())
        .filter(|&v| (60..=300).contains(&v))
        .unwrap_or(60)
}


/// A fixed route for benchmark runs (`VICTORY_BENCH_ROUTE`): the same
/// places, the same way, on every machine (game build 1.0.2.1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Route {
    /// `downtown`: a noclip flight around a 2400 m square over the city, at
    /// 30 m/s, 40 m above the ground, the camera sweeping side to side.
    Downtown,
    /// `citysweep` (alias `stress`): a continuous scripted camera flight
    /// through dense downtown (~3.2 min, 8 s warmup + 176.5 s measured +
    /// 8 s cooldown).
    CitySweep,
    /// `streets`: a 7-area street-level scripted camera flight (~4.8 min
    /// across busydowntown, golfisland, busybeach, clothingstore,
    /// roadconstructionsite, yhotelentrance, and a high-speed highway leg).
    Streets,
    /// `tour`: a 7-stop world streaming tour teleporting across the map with
    /// a 360-degree camera pan at each stop.
    Tour,
    /// `spin`: a single-stop 360-degree camera pan at busydowntown.
    Spin,
    /// `drive`: experimental. The game's AI drives the player's car to a fixed
    /// road point and back, with traffic, but may choose different roads; its
    /// measured scenes and lap times are not comparable between runs.
    Drive,
    /// `custom`: a user-supplied camera flight or tour file named by
    /// `VICTORY_BENCH_ROUTE_FILE` (diagnostic / custom scenes).
    Custom,
}

impl Route {
    /// The route `VICTORY_BENCH_ROUTE` names (case ignored), if any.
    pub fn parse(name: &str) -> Option<Route> {
        match name.trim().to_ascii_lowercase().as_str() {
            "downtown" => Some(Route::Downtown),
            "citysweep" | "stress" | "flight-stress" => Some(Route::CitySweep),
            "streets" => Some(Route::Streets),
            "tour" => Some(Route::Tour),
            "spin" => Some(Route::Spin),
            "drive" => Some(Route::Drive),
            "custom" => Some(Route::Custom),
            _ => None,
        }
    }

    /// Its canonical name, as `VICTORY_BENCH_ROUTE` takes it.
    pub fn name(self) -> &'static str {
        match self {
            Route::Downtown => "downtown",
            Route::CitySweep => "citysweep",
            Route::Streets => "streets",
            Route::Tour => "tour",
            Route::Spin => "spin",
            Route::Drive => "drive",
            Route::Custom => "custom",
        }
    }

    /// Default warm-up seconds skipped at the start of this route when no
    /// explicit route window has been published by the route runner.
    pub fn default_skip_seconds(self) -> f64 {
        match self {
            Route::Downtown | Route::Drive => ROUTE_SKIPPED_SECONDS,
            Route::CitySweep => 8.0,
            Route::Streets => 10.0,
            Route::Tour | Route::Spin | Route::Custom => 0.0,
        }
    }
}

/// The route asked for with `VICTORY_BENCH_ROUTE`, if a known one.
pub fn route() -> Option<Route> {
    static ROUTE: std::sync::OnceLock<Option<Route>> = std::sync::OnceLock::new();
    *ROUTE.get_or_init(|| {
        std::env::var("VICTORY_BENCH_ROUTE")
            .ok()
            .and_then(|v| Route::parse(&v))
    })
}

/// Optional file path for `VICTORY_BENCH_ROUTE=custom`.
pub fn route_file() -> Option<String> {
    std::env::var("VICTORY_BENCH_ROUTE_FILE")
        .ok()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
}

static ROUTE_STATE: std::sync::atomic::AtomicU8 =
    std::sync::atomic::AtomicU8::new(RouteState::Pending as u8);

const WINDOW_UNSET: u64 = u64::MAX;
static ROUTE_WINDOW_SKIP_MS: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(WINDOW_UNSET);
static ROUTE_WINDOW_END_MS: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(WINDOW_UNSET);

/// Records the measured window (`skip_s` warm-up, optional `end_s` before
/// cooldown) published by a route once parsed or started.
pub fn set_route_window(skip_s: f64, end_s: Option<f64>) {
    let to_ms = |s: f64| -> u64 {
        if s.is_finite() && s >= 0.0 {
            (s * 1000.0).round() as u64
        } else {
            0
        }
    };
    ROUTE_WINDOW_SKIP_MS.store(to_ms(skip_s), std::sync::atomic::Ordering::Relaxed);
    ROUTE_WINDOW_END_MS.store(
        end_s.map_or(WINDOW_UNSET, to_ms),
        std::sync::atomic::Ordering::Relaxed,
    );
}

/// Returns `(skip_seconds, optional_end_seconds)` for `route`, using any
/// window published by the route runner or the route's default warm-up skip.
pub fn route_window(route: Route) -> (f64, Option<f64>) {
    let skip_raw = ROUTE_WINDOW_SKIP_MS.load(std::sync::atomic::Ordering::Relaxed);
    let end_raw = ROUTE_WINDOW_END_MS.load(std::sync::atomic::Ordering::Relaxed);
    let skip = if skip_raw == WINDOW_UNSET {
        route.default_skip_seconds()
    } else {
        skip_raw as f64 / 1000.0
    };
    let end = (end_raw != WINDOW_UNSET).then_some(end_raw as f64 / 1000.0);
    (skip, end)
}

#[cfg(test)]
pub fn reset_route_window() {
    ROUTE_WINDOW_SKIP_MS.store(WINDOW_UNSET, std::sync::atomic::Ordering::Relaxed);
    ROUTE_WINDOW_END_MS.store(WINDOW_UNSET, std::sync::atomic::Ordering::Relaxed);
}

/// How the route asked for stands in a benchmark run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum RouteState {
    /// Asked for, not started yet.
    Pending,
    /// Under way at the end of the run.
    Running,
    /// Could not start: another build, a handler mismatch, or a fault before
    /// the route began. A benchmark run then goes on as a normal one.
    Failed,
    /// Failed after setup had begun to change the world (time, weather,
    /// invincibility, player position). The run is not a normal free-roam
    /// benchmark and its figures are not comparable.
    FailedAfterSetup,
    /// Ran, then stopped early.
    Stopped,
    /// A finite route finished cleanly before `VICTORY_BENCH_MINUTES` elapsed.
    Completed,
}

/// Sets how the route stands.
pub fn set_route_state(state: RouteState) {
    ROUTE_STATE.store(state as u8, std::sync::atomic::Ordering::Relaxed);
}

/// How the route asked for stands.
pub fn route_state() -> RouteState {
    match ROUTE_STATE.load(std::sync::atomic::Ordering::Relaxed) {
        x if x == RouteState::Running as u8 => RouteState::Running,
        x if x == RouteState::Failed as u8 => RouteState::Failed,
        x if x == RouteState::FailedAfterSetup as u8 => RouteState::FailedAfterSetup,
        x if x == RouteState::Stopped as u8 => RouteState::Stopped,
        x if x == RouteState::Completed as u8 => RouteState::Completed,
        _ => RouteState::Pending,
    }
}

/// Starts the route only if it is still pending. A concurrent failure (for
/// example the benchmark's wait timeout) wins; the caller must stop.
pub fn try_start_route() -> bool {
    ROUTE_STATE
        .compare_exchange(
            RouteState::Pending as u8,
            RouteState::Running as u8,
            std::sync::atomic::Ordering::Relaxed,
            std::sync::atomic::Ordering::Relaxed,
        )
        .is_ok()
}

/// The `downtown` flight: the square's corner (x, y), the ground height the
/// flight is measured from where the ground has not streamed in yet, the
/// side in metres, the speed in m/s and the height above the ground.
pub const DOWNTOWN_CORNER: (f32, f32) = (-2600.0, -1000.0);
pub const DOWNTOWN_GROUND: f32 = 5.0;
pub const DOWNTOWN_SIDE: f32 = 2400.0;
pub const DOWNTOWN_SPEED: f32 = 30.0;
pub const DOWNTOWN_UP: f32 = 40.0;

/// The `drive` route's two points (absolute map x, y), driven in order and
/// around again; the car starts at the first, facing the second. The second
/// is a vehicle-node point, but the AI may take different roads to it; the
/// route is experimental and its scenes are not comparable between runs.
pub const DRIVE_WAYPOINTS: [(f32, f32); 2] = [(-2556.0, 6948.0), (-2405.0, 6862.5)];

/// The game's heading (degrees, 0 north, counter-clockwise) of travel from
/// `from` to `to`.
pub fn heading(from: (f32, f32), to: (f32, f32)) -> f32 {
    (-(to.0 - from.0)).atan2(to.1 - from.1).to_degrees()
}

/// Where the `downtown` flight is `seconds` after it started: (x, y), the
/// heading, and the laps completed. Corner, then +x, +y, back -x, -y.
pub fn downtown_at(seconds: f32) -> ((f32, f32), f32, u32) {
    let side = DOWNTOWN_SIDE;
    let corners = [
        (0.0, 0.0),
        (side, 0.0),
        (side, side),
        (0.0, side),
        (0.0, 0.0),
    ];
    let travelled = seconds.max(0.0) * DOWNTOWN_SPEED;
    let d = travelled % (4.0 * side);
    let leg = ((d / side) as usize).min(3);
    let f = (d - leg as f32 * side) / side;
    let (a, b) = (corners[leg], corners[leg + 1]);
    let (x0, y0) = DOWNTOWN_CORNER;
    let at = (x0 + a.0 + (b.0 - a.0) * f, y0 + a.1 + (b.1 - a.1) * f);
    (at, heading(a, b), (travelled / (4.0 * side)) as u32)
}

/// The camera's sweep (radians, relative to the heading) `seconds` into the
/// flight: +-60 degrees over a 6 s period.
pub fn downtown_sweep(seconds: f32) -> f32 {
    (seconds * std::f32::consts::TAU / 6.0).sin() * 60f32.to_radians()
}

/// The flight's height over smoothed ground `ground` (none yet: the
/// reference height).
pub fn downtown_height(ground: Option<f32>) -> f32 {
    let floor = DOWNTOWN_GROUND + DOWNTOWN_UP;
    ground.map_or(floor, |g| floor.max(g + DOWNTOWN_UP))
}

