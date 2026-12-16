//! Scripted camera flight benchmarks (`citysweep`, `streets`, and custom flight
//! files).
//!
//! Moves the player using the title's own `START_PLAYER_TELEPORT` native
//! (avoiding per-tick `SET_ENTITY_COORDS_NO_OFFSET` stalls) and drives a native
//! scripted camera smoothly along Fritsch-Carlson cubic Hermite waypoints while
//! streaming focus follows the camera position and velocity.
//!
//! While a flight is active, a byte-verified detour on
//! `camBaseDirector::StopRendering` holds back only the title's empty-script
//! override stop (returning to `+0x18e_dde6`). All build 1.0.2.1 addresses and
//! prologues are verified against the mapped image before installing.

use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use super::bench_core::{self as bench, Route, RouteState};

use super::{
    BASE, DOES_CAM_EXIST, Entity, GET_IS_LOADING_SCREEN_ACTIVE, HAS_COLLISION_LOADED_AROUND_ENTITY,
    IS_LOAD_SCENE_ACTIVE, IS_PLAYER_TELEPORT_ACTIVE, IS_SCREEN_FADED_IN, Native, RouteError,
    SET_CAM_ACTIVE, SET_CAM_COORD, SET_CAM_FOV, SET_CAM_ROT, START_PLAYER_TELEPORT,
    STOP_PLAYER_TELEPORT, Step, UPDATE_PLAYER_TELEPORT, call, coords, f, freeze, player, vector,
};

pub(super) const CITYSWEEP_TEXT: &str = include_str!("routes/citysweep.txt");
pub(super) const STREETS_TEXT: &str = include_str!("routes/streets.txt");

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Waypoint {
    pub(super) name: String,
    pub(super) at: [f32; 3],
    pub(super) heading: f32,
    pub(super) pitch: f32,
    pub(super) seconds: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Area {
    pub(super) name: Option<String>,
    pub(super) route: Vec<Waypoint>,
    pub(super) player: Option<[f32; 3]>,
}

pub(super) fn parse_route(text: &str) -> Result<Vec<Area>, String> {
    let mut areas = Vec::<Area>::new();
    for (n, line) in text.lines().enumerate() {
        let line = line.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        let parts: Vec<&str> = line.split_whitespace().collect();
        let bad = |why: &str| format!("line {}: {why}: {line}", n + 1);
        let [name, rest @ ..] = &parts[..] else {
            unreachable!("a non-empty line has at least one token");
        };
        if *name == "area" {
            let [area] = rest[..] else {
                return Err(bad("want area NAME"));
            };
            if areas.first().is_some_and(|a| a.name.is_none()) {
                return Err(bad(
                    "waypoints or a `player` line before the first `area` line",
                ));
            }
            areas.push(Area {
                name: Some(area.to_owned()),
                route: Vec::new(),
                player: None,
            });
            continue;
        }
        let v: Vec<f32> = rest
            .iter()
            .map(|p| p.parse::<f32>().ok().filter(|v| v.is_finite()))
            .collect::<Option<_>>()
            .ok_or_else(|| bad("not numbers after the name"))?;
        if areas.is_empty() {
            areas.push(Area {
                name: None,
                route: Vec::new(),
                player: None,
            });
        }
        let area = areas.last_mut().expect("an area");
        if *name == "player" {
            let [x, y, z] = v[..] else {
                return Err(bad("want player x y z"));
            };
            if area.player.is_some() {
                return Err(bad("a second `player` line in one area"));
            }
            area.player = Some([x, y, z]);
            continue;
        }
        let [x, y, z, heading, pitch, seconds] = v[..] else {
            return Err(bad("want name x y z heading pitch seconds"));
        };
        if !(-89.0..=89.0).contains(&pitch) {
            return Err(bad("pitch outside -89..89 degrees"));
        }
        let route = &mut area.route;
        if seconds < 0.0 || (!route.is_empty() && seconds <= 0.0) {
            return Err(bad(
                "a leg takes more than 0 seconds (an area's first line: 0 or more)",
            ));
        }
        route.push(Waypoint {
            name: (*name).to_owned(),
            at: [x, y, z],
            heading,
            pitch,
            seconds,
        });
    }
    if areas.is_empty() {
        return Err("fewer than two waypoints".into());
    }
    if let Some(a) = areas.iter().find(|a| a.route.len() < 2) {
        return Err(format!(
            "fewer than two waypoints in {}",
            a.name.as_deref().unwrap_or("the file")
        ));
    }
    if areas[0].player.is_none() {
        return Err(format!(
            "no `player x y z` line in {}",
            areas[0].name.as_deref().unwrap_or("the file")
        ));
    }
    Ok(areas)
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Pose {
    pub(super) at: [f32; 3],
    pub(super) heading: f32,
    pub(super) pitch: f32,
    pub(super) velocity: [f32; 3],
}

pub(super) fn hold(route: &[Waypoint]) -> f32 {
    route[0].seconds
}

pub(super) fn length(route: &[Waypoint]) -> f32 {
    route.iter().map(|w| w.seconds).sum()
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Measurement {
    pub(super) start: f64,
    pub(super) end: f64,
    pub(super) has_markers: bool,
}

pub(super) fn measurement(route: &[Waypoint]) -> Result<Measurement, String> {
    let mut time = 0.0;
    let mut start = None;
    let mut end = None;
    for waypoint in route {
        time += f64::from(waypoint.seconds);
        match waypoint.name.as_str() {
            "measured" if start.is_none() && end.is_none() => start = Some(time),
            "cooldown" if start.is_some() && end.is_none() => end = Some(time),
            "measured" | "cooldown" => {
                return Err("duplicate or misordered benchmark marker".into());
            }
            _ => {}
        }
    }
    let window = Measurement {
        start: start.unwrap_or_else(|| f64::from(hold(route))),
        end: end.unwrap_or(time),
        has_markers: end.is_some(),
    };
    if window.start >= window.end || end == Some(time) {
        return Err("benchmark markers must enclose measurement and leave a cooldown leg".into());
    }
    Ok(window)
}

fn turn(a: f32, b: f32) -> f32 {
    (b - a + 180.0).rem_euclid(360.0) - 180.0
}

fn values(w: &Waypoint, near: f32) -> [f32; 5] {
    [
        w.at[0],
        w.at[1],
        w.at[2],
        near + turn(near, w.heading),
        w.pitch,
    ]
}

/// Speed is capped at 3 times the slower adjacent leg (Fritsch-Carlson) so a
/// long slow leg between fast legs never overshoots and reverses.
fn rates(route: &[Waypoint], i: usize) -> [f32; 5] {
    if i == 0 {
        if hold(route) > 0.0 {
            return [0.0; 5];
        }
        let (a, b) = (&route[0], &route[1]);
        let (p, q) = (values(a, a.heading), values(b, a.heading));
        return std::array::from_fn(|k| (q[k] - p[k]) / b.seconds);
    }
    if i + 1 == route.len() {
        return [0.0; 5];
    }
    let (before, after) = (&route[i - 1], &route[i + 1]);
    let h = route[i].heading;
    let (p, c, q) = (values(before, h), values(&route[i], h), values(after, h));
    let (s, t) = (route[i].seconds, after.seconds);
    let speed = |v: [f32; 5]| v[0].hypot(v[1]).hypot(v[2]);
    let m = [0, 1, 2, 3, 4].map(|k| (q[k] - p[k]) / (s + t));
    let leg = |a: [f32; 5], b: [f32; 5], dt: f32| speed([0, 1, 2, 3, 4].map(|k| (b[k] - a[k]) / dt));
    let most = 3.0 * leg(p, c, s).min(leg(c, q, t));
    let fast = speed(m);
    if fast > most && fast > 0.0 {
        m.map(|v| v * most / fast)
    } else {
        m
    }
}

fn stationary_pose(w: &Waypoint) -> Pose {
    Pose {
        at: w.at,
        heading: w.heading,
        pitch: w.pitch,
        velocity: [0.0; 3],
    }
}

pub(super) fn pose(route: &[Waypoint], t: f32) -> Pose {
    let mut s = t - hold(route);
    if s < 0.0 {
        return stationary_pose(&route[0]);
    }
    for i in 0..route.len() - 1 {
        let (a, b) = (&route[i], &route[i + 1]);
        if s < b.seconds {
            let (span, frac) = (b.seconds, s / b.seconds);
            let (p, q) = (values(a, a.heading), values(b, a.heading));
            let (m, n) = (rates(route, i), rates(route, i + 1));
            let (f2, f3) = (frac * frac, frac * frac * frac);
            let v = |k: usize| {
                (2.0 * f3 - 3.0 * f2 + 1.0) * p[k]
                    + (f3 - 2.0 * f2 + frac) * span * m[k]
                    + (3.0 * f2 - 2.0 * f3) * q[k]
                    + (f3 - f2) * span * n[k]
            };
            let dv = |k: usize| {
                (6.0 * f2 - 6.0 * frac) * (p[k] - q[k]) / span
                    + (3.0 * f2 - 4.0 * frac + 1.0) * m[k]
                    + (3.0 * f2 - 2.0 * frac) * n[k]
            };
            return Pose {
                at: [v(0), v(1), v(2)],
                heading: v(3),
                pitch: v(4),
                velocity: [dv(0), dv(1), dv(2)],
            };
        }
        s -= b.seconds;
    }
    stationary_pose(&route[route.len() - 1])
}

pub(super) fn area_at(areas: &[Area], t: f32) -> (usize, f32) {
    let mut s = t;
    for (k, a) in areas.iter().enumerate() {
        if s < length(&a.route) || k + 1 == areas.len() {
            return (k, s);
        }
        s -= length(&a.route);
    }
    unreachable!("a parsed flight has at least one area")
}

pub(super) fn flight_pose(areas: &[Area], t: f32) -> Pose {
    let (k, s) = area_at(areas, t);
    pose(&areas[k].route, s)
}

pub(super) fn total(areas: &[Area]) -> f32 {
    areas.iter().map(|a| length(&a.route)).sum()
}

fn mark(areas: &[Area], k: usize) -> Option<f32> {
    let a = areas.get(k / 2)?;
    let end = if k.is_multiple_of(2) {
        hold(&a.route)
    } else {
        length(&a.route)
    };
    Some(total(&areas[..k / 2]) + end)
}

fn label(areas: &[Area], k: usize) -> String {
    format!(
        "area {}/{} {}",
        k + 1,
        areas.len(),
        areas[k].name.as_deref().unwrap_or("route")
    )
}

// ---------------------------------------------------------------------------
// Build 1.0.2.1 script camera director sites & StopRendering guard
// ---------------------------------------------------------------------------

const FOV: f32 = 60.0;
const LOG_EVERY: Duration = Duration::from_secs(5);
const ARRIVE_M: f32 = 5.0;
const TELEPORT_RETRY_TICKS: u32 = 60;
const TELEPORT_MAX_TICKS: u32 = 900;
const TELEPORT_MAX_WAIT: Duration = Duration::from_secs(60);
const INTRO_SETTLE: Duration = Duration::from_secs(3);

const DIRECTOR: usize = 0x4ee_7630;
const CREATE: usize = 0x5a7_34c0;
const DESTROY: usize = 0x57f_3240;
const START: usize = 0x5b7_edc0;
const STOP: usize = 0x18e_dfa0;
/// Return address of the override's call to `StopRendering` when its list of
/// rendering scripts is empty; only this stop is held back during a flight.
const HELD_FROM: usize = 0x18e_dde6;
const STOP_BYTES: &[u8] = &[
    0x41, 0x57, 0x41, 0x56, 0x56, 0x57, 0x55, 0x53, 0x48, 0x83, 0xec, 0x28, 0x85, 0xd2, 0x75, 0x17,
    0xc7, 0x81, 0x58, 0x02, 0x00, 0x00, 0x03, 0x00,
];
const FOCUS: usize = 0x275_ff60;
const CLEAR_FOCUS: usize = 0x588_5500;
const LOCK_ENTER: usize = 0x4b40;
const LOCK_LEAVE: usize = 0x4d9_dab0;
const SCRIPT_LOCK: usize = 0xaad_44e0;
const CREATE_ALLOWED: usize = 0xab7_f998;
const CREATE_BODY: usize = CREATE + 0x0f;
const FOCUS_STATE: usize = 0xab5_6f20;
const RENDER_STATE: usize = 0x258;
const DEFAULT_SCRIPTED_CAMERA: u32 = 0x0192_86a9;

const SITES: [(&str, usize, &[u8]); 10] = [
    (
        "GetScriptCamDirector",
        DIRECTOR,
        &[0x48, 0x8b, 0x05, 0xb9, 0x76, 0xb1, 0x04, 0xc3],
    ),
    (
        "camScriptDirector::CreateCamera",
        CREATE,
        &[
            0x56, 0x57, 0x48, 0x83, 0xec, 0x28, 0x80, 0x3d, 0xcb, 0xc4, 0x10, 0x05, 0x01, 0x75,
            0x66, 0x48, 0x89, 0xcf, 0x89, 0xd1, 0xba, 0x88, 0xce, 0x12,
        ],
    ),
    (
        "camScriptDirector::DestroyCamera",
        DESTROY,
        &[
            0x56, 0x57, 0x53, 0x48, 0x83, 0xec, 0x30, 0x48, 0x89, 0xce, 0x89, 0xd1, 0xe8, 0x8f,
            0x77, 0x34, 0xfc, 0x48, 0x85, 0xc0, 0x74, 0x57, 0x48, 0x8d,
        ],
    ),
    (
        "camBaseDirector::StartRendering",
        START,
        &[
            0x41, 0x56, 0x56, 0x57, 0x55, 0x53, 0x48, 0x83, 0xec, 0x20, 0x85, 0xd2, 0x75, 0x15,
            0xc7, 0x81, 0x58, 0x02, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00,
        ],
    ),
    ("camBaseDirector::StopRendering", STOP, STOP_BYTES),
    (
        "Streaming_SetFocusPosAndVel",
        FOCUS,
        &[
            0xc7, 0x05, 0xb6, 0x6f, 0x3f, 0x08, 0x02, 0x00, 0x00, 0x00, 0xc5, 0xf8, 0x28, 0x01,
            0xc5, 0xf8, 0x29, 0x05, 0xba, 0x6f, 0x3f, 0x08, 0xc5, 0xf8,
        ],
    ),
    (
        "Streaming_ClearFocus",
        CLEAR_FOCUS,
        &[
            0xc7, 0x05, 0x16, 0x1a, 0x2d, 0x05, 0x00, 0x00, 0x00, 0x00, 0xc3,
        ],
    ),
    // First 18 bytes stop right before `mov rax, gs:[0x58]`, which victory-loader's
    // TLS rewriter patches in memory before `bench_route::apply_asked` runs.
    (
        "Lock_Enter",
        LOCK_ENTER,
        &[
            0x41, 0x57, 0x41, 0x56, 0x56, 0x57, 0x55, 0x53, 0x48, 0x83, 0xec, 0x28, 0x8b, 0x69,
            0x1c, 0x48, 0x8b, 0x19,
        ],
    ),
    (
        "Lock_Leave",
        LOCK_LEAVE,
        &[
            0x48, 0x8b, 0x01, 0xff, 0x49, 0x10, 0x75, 0x2a, 0x49, 0xb8, 0x00, 0x00, 0x00, 0x00,
            0xff, 0xff, 0xff, 0xff, 0x44, 0x8d, 0x48, 0xff, 0x48, 0x89,
        ],
    ),
    (
        "SET_CAM_ACTIVE script lock lea",
        0x3cd_64af,
        &[0x48, 0x8d, 0x3d, 0x2a, 0xe0, 0xdf, 0x06],
    ),
];

#[repr(C, align(16))]
struct Float4([f32; 4]);

/// Enters `camScriptDirector::CreateCamera` past the `CREATE_ALLOWED` byte check,
/// building the exact prologue frame expected by its epilogue.
///
/// # Safety
/// `body` must point to `base + CREATE_BODY` after `SITES` verified `CREATE`.
#[unsafe(naked)]
unsafe extern "win64" fn past_check(_dir: usize, _metadata: u32, _body: usize) -> i32 {
    core::arch::naked_asm!("push rsi", "push rdi", "sub rsp, 0x28", "jmp r8")
}

static GUARDED: AtomicUsize = AtomicUsize::new(0);
static STOP_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static GUARD_BASE: AtomicUsize = AtomicUsize::new(0);
static HELD_BACK: AtomicU32 = AtomicU32::new(0);

pub(super) fn disarm() {
    GUARDED.store(0, Ordering::Release);
}

#[unsafe(naked)]
extern "win64" fn stop_entry() {
    core::arch::naked_asm!("mov r9, [rsp]", "jmp {f}", f = sym stop_guarded)
}

extern "win64" fn stop_guarded(dir: usize, blend_ms: u32, flag: u8, from: usize) {
    if dir != 0 && dir == GUARDED.load(Ordering::Acquire) {
        let from = from.wrapping_sub(GUARD_BASE.load(Ordering::Relaxed));
        if from != HELD_FROM {
            tracing::warn!(
                "camera flight: let through a stop of the script camera, blend {blend_ms} ms, called from +{from:#x}"
            );
        } else {
            let n = HELD_BACK.fetch_add(1, Ordering::Relaxed) + 1;
            if n <= 5 {
                tracing::warn!(
                    "camera flight: held back the title's stop of the script camera ({n}), blend {blend_ms} ms, called from +{from:#x}"
                );
            }
            return;
        }
    }
    // SAFETY: original trampoline installed by `crate::detour::detour`.
    let original: extern "win64" fn(usize, u32, u8) =
        unsafe { std::mem::transmute(STOP_ORIGINAL.load(Ordering::Acquire)) };
    original(dir, blend_ms, flag);
}

/// Verifies all 10 build 1.0.2.1 camera-director sites and installs the
/// `StopRendering` guard detour.
///
/// # Safety
/// `base..base + size` is the mapped title image and no title thread is running.
pub(super) unsafe fn verify_and_install(base: usize, size: usize) -> Result<(), String> {
    for &(name, rva, expected) in &SITES {
        if rva + expected.len() > size {
            return Err(format!("{name} (+{rva:#x}) is outside the image"));
        }
        // SAFETY: range verified inside the mapped image above.
        let actual = unsafe { std::slice::from_raw_parts((base + rva) as *const u8, expected.len()) };
        if actual != expected {
            return Err(format!("{name} (+{rva:#x}) bytes do not match 1.0.2.1"));
        }
    }
    GUARD_BASE.store(base, Ordering::Relaxed);
    // SAFETY: `STOP_BYTES[..12]` is six pushes + `sub rsp, 0x28` (no branches or RIP-relative operands).
    unsafe {
        crate::detour::detour(
            base + STOP,
            &STOP_BYTES[..12],
            &[],
            stop_entry as *const () as usize,
            &STOP_ORIGINAL,
        )
    }
    .map_err(|e| format!("StopRendering detour failed: {e}"))
}

struct Title(usize);

impl Title {
    fn director(&self) -> usize {
        // SAFETY: `SITES` verified `DIRECTOR`.
        let func: extern "win64" fn() -> usize = unsafe { std::mem::transmute(self.0 + DIRECTOR) };
        func()
    }

    fn locked<R>(&self, body: impl FnOnce() -> R) -> R {
        // SAFETY: `SITES` verified `LOCK_ENTER`, `LOCK_LEAVE`, and `SCRIPT_LOCK`.
        let enter: extern "win64" fn(usize) = unsafe { std::mem::transmute(self.0 + LOCK_ENTER) };
        let leave: extern "win64" fn(usize) = unsafe { std::mem::transmute(self.0 + LOCK_LEAVE) };
        enter(self.0 + SCRIPT_LOCK);
        let r = body();
        leave(self.0 + SCRIPT_LOCK);
        r
    }

    fn create(&self, dir: usize) -> i32 {
        // SAFETY: `SITES` verified `CREATE` and `CREATE_BODY`.
        self.locked(|| unsafe { past_check(dir, DEFAULT_SCRIPTED_CAMERA, self.0 + CREATE_BODY) })
    }

    fn destroy(&self, dir: usize, camera: i32) {
        // SAFETY: `SITES` verified `DESTROY`.
        let func: extern "win64" fn(usize, i32) = unsafe { std::mem::transmute(self.0 + DESTROY) };
        self.locked(|| func(dir, camera));
    }

    fn render(&self, dir: usize, on: bool) {
        // SAFETY: `SITES` verified `START` and `STOP`.
        let func: extern "win64" fn(usize, u32, u8) =
            unsafe { std::mem::transmute(self.0 + if on { START } else { STOP }) };
        func(dir, 0, 1);
    }

    fn read(&self, at: usize) -> u32 {
        // SAFETY: `at` is a 4-byte aligned field inside `.data` or the live director.
        unsafe { (at as *const u32).read_volatile() }
    }

    fn focus(&self, at: [f32; 3], velocity: [f32; 3]) {
        let (p, v) = (
            Float4([at[0], at[1], at[2], 0.0]),
            Float4([velocity[0], velocity[1], velocity[2], 0.0]),
        );
        // SAFETY: `SITES` verified `FOCUS`; both inputs are 16-byte aligned.
        let func: extern "win64" fn(*const Float4, *const Float4) =
            unsafe { std::mem::transmute(self.0 + FOCUS) };
        func(&p, &v);
    }

    fn clear_focus(&self) {
        // SAFETY: `SITES` verified `CLEAR_FOCUS`.
        let func: extern "win64" fn() = unsafe { std::mem::transmute(self.0 + CLEAR_FOCUS) };
        func();
    }
}

// ---------------------------------------------------------------------------
// Native helpers & Teleport state machine (shared with tour.rs)
// ---------------------------------------------------------------------------

pub(super) fn start_player_teleport(at: [f32; 3], radians: f32) -> Step<()> {
    let v = vector(at[0], at[1], at[2]);
    call(
        START_PLAYER_TELEPORT,
        &[0, v[0], v[1], f(radians), 0, 0, 0, 0, 0],
    )
    .map(drop)
}

pub(super) fn is_player_teleport_active() -> Step<bool> {
    Ok(call(IS_PLAYER_TELEPORT_ACTIVE, &[])?[0] & 0xff != 0)
}

pub(super) fn update_player_teleport() -> Step<bool> {
    Ok(call(UPDATE_PLAYER_TELEPORT, &[0])?[0] & 0xff != 0)
}

pub(super) fn stop_player_teleport() -> Step<()> {
    call(STOP_PLAYER_TELEPORT, &[]).map(drop)
}

pub(super) fn has_collision_loaded(ped: Entity) -> Step<bool> {
    Ok(call(HAS_COLLISION_LOADED_AROUND_ENTITY, &[ped.0[0], ped.0[1]])?[0] & 0xff != 0)
}

fn native_flag(native: Native) -> Step<bool> {
    Ok(call(native, &[])?[0] & 0xff != 0)
}

fn camera_call(native: Native, camera: i32, rest: &[u64]) -> Step<u64> {
    let mut args = Vec::with_capacity(1 + rest.len());
    args.push(u64::from(camera as u32));
    args.extend_from_slice(rest);
    Ok(call(native, &args)?[0])
}

fn place(camera: i32, p: &Pose) -> Step<()> {
    let at = vector(p.at[0], p.at[1], p.at[2]);
    camera_call(SET_CAM_COORD, camera, &at)?;
    let rot = vector(p.pitch.to_radians(), 0.0, p.heading.to_radians());
    camera_call(SET_CAM_ROT, camera, &[rot[0], rot[1], 2, 0])?;
    Ok(())
}

pub(super) fn at_destination(p: (f32, f32, f32), to: [f32; 3]) -> bool {
    (p.0 - to[0]).hypot(p.1 - to[1]) < ARRIVE_M
}

pub(super) struct Teleport {
    to: [f32; 3],
    radians: f32,
    pub(super) waited: u32,
    asked: u32,
    since: Instant,
}

pub(super) enum Arrival {
    Under,
    There { at: [f32; 3] },
    Not([f32; 3]),
}

impl Teleport {
    pub(super) fn start(to: [f32; 3], radians: f32) -> Step<Self> {
        start_player_teleport(to, radians)?;
        Ok(Self {
            to,
            radians,
            waited: 0,
            asked: 0,
            since: Instant::now(),
        })
    }

    fn capped(&self) -> bool {
        let limit = Duration::from_secs(bench::route_ground_wait_seconds()).max(TELEPORT_MAX_WAIT);
        self.waited >= TELEPORT_MAX_TICKS && self.since.elapsed() >= limit
    }

    pub(super) fn step(&mut self, require_ended: bool) -> Step<Arrival> {
        self.waited += 1;
        if self.waited < 3 {
            return Ok(Arrival::Under);
        }
        let active = is_player_teleport_active()?;
        let p = coords(player()?)?;
        let there = at_destination(p, self.to);
        if active && !self.capped() {
            return Ok(Arrival::Under);
        }
        if !there || (active && require_ended) {
            if self.capped() {
                if active {
                    stop_player_teleport()?;
                }
                return Ok(Arrival::Not([p.0, p.1, p.2]));
            }
            if self.waited - self.asked >= TELEPORT_RETRY_TICKS {
                self.asked = self.waited;
                start_player_teleport(self.to, self.radians)?;
            }
            return Ok(Arrival::Under);
        }
        if active {
            stop_player_teleport()?;
        }
        let _ = update_player_teleport()?;
        Ok(Arrival::There { at: [p.0, p.1, p.2] })
    }
}

pub(super) fn intro_settle(
    since: Option<Instant>,
    loading: bool,
    faded_in: bool,
    load_scene: bool,
    now: Instant,
) -> (Option<Instant>, bool) {
    if loading || !faded_in || load_scene {
        return (None, false);
    }
    let since = since.unwrap_or(now);
    (Some(since), now.duration_since(since) >= INTRO_SETTLE)
}

// ---------------------------------------------------------------------------
// ScriptedFlight state machine
// ---------------------------------------------------------------------------

enum FlightPhase {
    Teleport(Teleport),
    Load {
        since: Instant,
        intro_since: Option<Instant>,
    },
    Fly(Flying),
    Done,
}

struct Flying {
    camera: i32,
    director: usize,
    player: Entity,
    made: Instant,
    marks: usize,
    area: usize,
    moving: Option<(usize, Teleport)>,
    retakes: u32,
    logged: Instant,
}

pub(super) struct ScriptedFlight {
    route_name: &'static str,
    areas: Vec<Area>,
    window: Option<Measurement>,
    phase: FlightPhase,
}

impl ScriptedFlight {
    pub(super) fn from_route(route: Route, source: &str) -> Result<Self, String> {
        let areas = parse_route(source)?;
        let window = if areas.len() == 1 {
            Some(measurement(&areas[0].route)?)
        } else {
            None
        };
        Ok(Self {
            route_name: route.name(),
            areas,
            window,
            phase: FlightPhase::Done,
        })
    }

    pub(super) fn begin_setup(&mut self) -> Step<()> {
        let to = self.areas[0]
            .player
            .ok_or_else(|| RouteError::Failed("no player spawn coordinate in area 0".into()))?;
        let heading = self.areas[0].route[0].heading.to_radians();
        let me = player()?;
        freeze(me, false)?;
        let tp = Teleport::start(to, heading)?;
        tracing::info!(
            route = self.route_name,
            areas = self.areas.len(),
            total_s = format_args!("{:.1}", total(&self.areas)),
            "bench route: {}: teleporting player to ({:.1}, {:.1}, {:.1})",
            self.route_name,
            to[0],
            to[1],
            to[2]
        );
        self.phase = FlightPhase::Teleport(tp);
        Ok(())
    }

    /// Advances the flight by one game frame. Returns `Ok(true)` once completed.
    pub(super) fn step(&mut self) -> Step<bool> {
        let base = BASE.load(Ordering::Relaxed);
        let title = Title(base);
        let phase = std::mem::replace(&mut self.phase, FlightPhase::Done);
        match phase {
            FlightPhase::Teleport(mut tp) => match tp.step(false)? {
                Arrival::Under => {
                    self.phase = FlightPhase::Teleport(tp);
                }
                Arrival::There { at } => {
                    tracing::info!(
                        route = self.route_name,
                        waited = tp.waited,
                        "bench route: {}: player arrived at ({:.1}, {:.1}, {:.1}); waiting for collision and fade-in",
                        self.route_name,
                        at[0],
                        at[1],
                        at[2]
                    );
                    self.phase = FlightPhase::Load {
                        since: Instant::now(),
                        intro_since: None,
                    };
                }
                Arrival::Not(at) => {
                    return Err(RouteError::Failed(format!(
                        "{}: player teleport timed out at ({:.1}, {:.1}, {:.1})",
                        self.route_name, at[0], at[1], at[2]
                    )));
                }
            },
            FlightPhase::Load {
                since,
                mut intro_since,
            } => {
                let me = player()?;
                let col = has_collision_loaded(me)?;
                let limit =
                    Duration::from_secs(bench::route_ground_wait_seconds()).max(Duration::from_secs(120));
                if !col {
                    if since.elapsed() >= limit {
                        return Err(RouteError::Failed(format!(
                            "{}: collision did not load in {} s",
                            self.route_name,
                            limit.as_secs()
                        )));
                    }
                    self.phase = FlightPhase::Load {
                        since,
                        intro_since: None,
                    };
                    return Ok(false);
                }
                let loading = native_flag(GET_IS_LOADING_SCREEN_ACTIVE)?;
                let faded_in = native_flag(IS_SCREEN_FADED_IN)?;
                let load_scene = native_flag(IS_LOAD_SCENE_ACTIVE)?;
                let (next_intro, settled) =
                    intro_settle(intro_since, loading, faded_in, load_scene, Instant::now());
                intro_since = next_intro;
                if !settled {
                    if since.elapsed() >= limit {
                        return Err(RouteError::Failed(format!(
                            "{}: title intro/fade did not settle in {} s (loading={loading}, faded_in={faded_in}, load_scene={load_scene})",
                            self.route_name,
                            limit.as_secs()
                        )));
                    }
                    self.phase = FlightPhase::Load { since, intro_since };
                    return Ok(false);
                }
                let flying = self.start_camera(&title)?;
                self.phase = FlightPhase::Fly(flying);
            }
            FlightPhase::Fly(mut f) => {
                let me = player()?;
                if !me.valid() {
                    end_camera(&f, &title, false);
                    return Err(RouteError::Failed(format!(
                        "{}: player ped went away during camera flight",
                        self.route_name
                    )));
                }
                if camera_call(DOES_CAM_EXIST, f.camera, &[])? as u32 == 0 {
                    end_camera(&f, &title, true);
                    return Err(RouteError::Failed(format!(
                        "{}: the title removed the scripted camera",
                        self.route_name
                    )));
                }
                let t = f.made.elapsed().as_secs_f32();
                while let Some(at) = mark(&self.areas, f.marks)
                    && t >= at
                {
                    let (k, starts) = (f.marks / 2, f.marks.is_multiple_of(2));
                    if self.areas[k].name.is_some() {
                        tracing::info!(
                            "bench route: {}: {}: {} at t={t:.1} s",
                            self.route_name,
                            label(&self.areas, k),
                            if starts { "start" } else { "done" }
                        );
                    }
                    f.marks += 1;
                }
                let k = area_at(&self.areas, t).0;
                if k != f.area {
                    f.area = k;
                    if let Some(to) = self.areas[k].player {
                        if let Some((j, _)) = f.moving.take() {
                            if is_player_teleport_active().unwrap_or(false) {
                                let _ = stop_player_teleport();
                            }
                            tracing::warn!(
                                "bench route: {}: {}: player teleport was still active at area cut",
                                self.route_name,
                                label(&self.areas, j)
                            );
                        }
                        freeze(f.player, false)?;
                        let heading = self.areas[k].route[0].heading.to_radians();
                        let tp = Teleport::start(to, heading)?;
                        f.moving = Some((k, tp));
                        tracing::info!(
                            "bench route: {}: {}: sending player to ({:.1}, {:.1}, {:.1})",
                            self.route_name,
                            label(&self.areas, k),
                            to[0],
                            to[1],
                            to[2]
                        );
                    }
                }
                if let Some((k, tp)) = &mut f.moving {
                    let area_idx = *k;
                    match tp.step(false)? {
                        Arrival::Under => {}
                        Arrival::There { at } => {
                            freeze(f.player, true)?;
                            let waited = tp.waited;
                            f.moving = None;
                            tracing::info!(
                                "bench route: {}: {}: player arrived after {waited} ticks at ({:.1}, {:.1}, {:.1})",
                                self.route_name,
                                label(&self.areas, area_idx),
                                at[0],
                                at[1],
                                at[2]
                            );
                        }
                        Arrival::Not(at) => {
                            freeze(f.player, true)?;
                            f.moving = None;
                            tracing::warn!(
                                "bench route: {}: {}: player teleport timed out at ({:.1}, {:.1}, {:.1})",
                                self.route_name,
                                label(&self.areas, area_idx),
                                at[0],
                                at[1],
                                at[2]
                            );
                        }
                    }
                }
                if t >= total(&self.areas) {
                    end_camera(&f, &title, true);
                    tracing::info!(
                        "bench route: {}: completed ({:.1} s, retakes={}, held_back={})",
                        self.route_name,
                        t,
                        f.retakes,
                        HELD_BACK.load(Ordering::Relaxed)
                    );
                    bench::set_route_state(RouteState::Completed);
                    self.phase = FlightPhase::Done;
                    return Ok(true);
                }
                let p = flight_pose(&self.areas, t);
                place(f.camera, &p)?;
                title.focus(p.at, p.velocity);
                let state = title.read(f.director + RENDER_STATE);
                if state > 1 {
                    title.render(f.director, true);
                    f.retakes += 1;
                    if f.retakes <= 5 {
                        tracing::warn!(
                            "bench route: {}: retook script camera (render_state={state}, retakes={})",
                            self.route_name,
                            f.retakes
                        );
                    }
                }
                if f.logged.elapsed() >= LOG_EVERY {
                    f.logged = Instant::now();
                    tracing::info!(
                        "bench route: {}: t={t:.1}s pos=({:.1}, {:.1}, {:.1}) hdg={:.1} pitch={:.1}",
                        self.route_name,
                        p.at[0],
                        p.at[1],
                        p.at[2],
                        p.heading,
                        p.pitch
                    );
                }
                self.phase = FlightPhase::Fly(f);
            }
            FlightPhase::Done => return Ok(true),
        }
        Ok(false)
    }

    pub(super) fn cleanup(&mut self) {
        let base = BASE.load(Ordering::Relaxed);
        if base == 0 {
            disarm();
            return;
        }
        let title = Title(base);
        if let FlightPhase::Fly(f) = std::mem::replace(&mut self.phase, FlightPhase::Done) {
            end_camera(&f, &title, true);
        } else {
            disarm();
        }
    }

    fn start_camera(&self, title: &Title) -> Step<Flying> {
        let director = title.director();
        if director < 0x10000 {
            return Err(RouteError::Failed(format!(
                "no script camera director ({director:#x})"
            )));
        }
        let allowed = title.read(title.0 + CREATE_ALLOWED) & 0xff;
        let camera = title.create(director);
        if camera < 0 {
            return Err(RouteError::Failed(format!(
                "title returned no scripted camera (create_flag={allowed})"
            )));
        }
        let focus_was = title.read(title.0 + FOCUS_STATE);
        let p = flight_pose(&self.areas, 0.0);
        camera_call(SET_CAM_FOV, camera, &[f(FOV)])?;
        place(camera, &p)?;
        camera_call(SET_CAM_ACTIVE, camera, &[1])?;
        HELD_BACK.store(0, Ordering::Relaxed);
        GUARDED.store(director, Ordering::Release);
        title.render(director, true);
        title.focus(p.at, p.velocity);
        let me = player()?;
        freeze(me, true)?;

        if let Some(w) = self.window {
            bench::set_route_window(w.start, w.has_markers.then_some(w.end));
        } else {
            bench::set_route_window(f64::from(hold(&self.areas[0].route)), None);
        }
        if !bench::try_start_route() {
            disarm();
            title.render(director, false);
            title.destroy(director, camera);
            title.clear_focus();
            let _ = freeze(me, false);
            return Err(RouteError::Failed(
                "the benchmark route state changed before start".into(),
            ));
        }
        tracing::info!(
            "bench route: {}: start (camera={camera}, create_flag={allowed}, focus_was={focus_was}, areas={}, total={:.1} s)",
            self.route_name,
            self.areas.len(),
            total(&self.areas)
        );
        let now = Instant::now();
        Ok(Flying {
            camera,
            director,
            player: me,
            made: now,
            marks: 0,
            area: 0,
            moving: None,
            retakes: 0,
            logged: now,
        })
    }
}

fn end_camera(f: &Flying, title: &Title, release_player: bool) {
    disarm();
    title.render(f.director, false);
    title.destroy(f.director, f.camera);
    title.clear_focus();
    if release_player {
        if f.moving.is_some() && is_player_teleport_active().unwrap_or(false) {
            let _ = stop_player_teleport();
        }
        let _ = freeze(f.player, false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_citysweep_route_parses_with_markers_and_finite_poses() {
        let areas = parse_route(CITYSWEEP_TEXT).expect("citysweep route parses");
        assert_eq!(areas.len(), 1);
        assert_eq!(areas[0].name.as_deref(), Some("citysweep"));
        assert!(areas[0].player.is_some());
        let w = measurement(&areas[0].route).expect("measurement markers valid");
        assert!(w.has_markers);
        assert!((w.start - 8.0).abs() < 0.01, "start={}", w.start);
        assert!((w.end - 184.5).abs() < 0.01, "end={}", w.end);
        let dur = total(&areas);
        assert!((dur - 192.5).abs() < 0.1, "dur={dur}");
        for step in [0.0, 4.0, 8.0, 90.0, 184.5, dur] {
            let p = flight_pose(&areas, step);
            assert!(p.at.iter().all(|v| v.is_finite()));
            assert!(p.velocity.iter().all(|v| v.is_finite()));
            assert!(p.heading.is_finite() && p.pitch.is_finite());
        }
    }

    #[test]
    fn embedded_streets_route_parses_seven_areas() {
        let areas = parse_route(STREETS_TEXT).expect("streets route parses");
        assert_eq!(areas.len(), 7);
        assert_eq!(areas[0].name.as_deref(), Some("busydowntown"));
        assert_eq!(areas[6].name.as_deref(), Some("fast"));
        assert!((hold(&areas[0].route) - 10.0).abs() < 0.01);
        let dur = total(&areas);
        assert!((dur - 289.1).abs() < 1.0, "dur={dur}");
        for step in [0.0, 10.0, 50.0, 150.0, 280.0, dur] {
            let p = flight_pose(&areas, step);
            assert!(p.at.iter().all(|v| v.is_finite()));
            assert!(p.heading.is_finite() && p.pitch.is_finite());
        }
    }

    #[test]
    fn intro_settle_resets_whenever_a_condition_drops() {
        let t0 = Instant::now();
        let at = |ms| t0 + Duration::from_millis(ms);
        assert_eq!(intro_settle(None, false, true, false, at(0)), (Some(at(0)), false));
        assert_eq!(
            intro_settle(Some(at(0)), false, true, false, at(2999)),
            (Some(at(0)), false)
        );
        assert_eq!(
            intro_settle(Some(at(0)), false, true, false, at(3000)),
            (Some(at(0)), true)
        );
        assert_eq!(
            intro_settle(Some(at(0)), true, true, false, at(2000)),
            (None, false)
        );
        assert_eq!(
            intro_settle(Some(at(0)), false, false, false, at(2000)),
            (None, false)
        );
        assert_eq!(
            intro_settle(Some(at(0)), false, true, true, at(2000)),
            (None, false)
        );
    }
}
