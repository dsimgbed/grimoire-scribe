//! light.h: the Kindle's front light (brightness + warmth), through the system power service so
//! the stock UI stays in sync (same lipc properties KOReader uses: com.lab126.powerd flIntensity
//! and currentAmberLevel). Implemented by light_kindle.c and the simulator.

use crate::status::Battery;

use std::cell::Cell;

thread_local! {
    /// Facade cache for callers on the input path. It is populated by explicit reads/refreshes
    /// and kept current by the set wrappers, so `light_cached` never reaches the platform.
    /// (intensity, warmth, auto brightness)
    static LIGHT_CACHE: Cell<(i32, i32, i32)> = const { Cell::new((-1, -1, -1)) };
}

// light.h is implemented by light_kindle.c on the Kindle and by the simulator (sim_sdl.c); host
// builds link none (platform_none.rs). These forward to it, through the build's platform
// (platform.rs).
// (the in-tree platforms' methods need the trait in scope; a registered `dyn` platform's do not)
#[cfg_attr(feature = "external-platform", allow(unused_imports))]
use crate::platform::{active, Platform};

pub const LIGHT_MAX: i32 = 24;

/// What of the device Grimoire looks after itself on a platform (`sys_services`). On the Kindle all
/// of it. A platform whose system joins networks, pairs controllers or installs apps itself, that is
/// not KOReader's host, that hands over positions already calibrated, or that owns sleep says no to
/// that one, and Settings leaves its row or button out (and the Buttons and Gestures lists the actions
/// that need it: actions.rs, `action_offered`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Services {
    /// the Wi-Fi sheet: the radio and the device's saved networks
    pub wifi: bool,
    /// the Pair sheet: the Bluetooth helper, and pairing a controller with it
    pub pairing: bool,
    /// Settings > Updates
    pub updates: bool,
    /// the KOReader sheet
    pub koreader: bool,
    /// Calibrate pen and touch
    pub calibration: bool,
    /// Sleep: the device sleeps when Grimoire asks (`sys_request_sleep`), shows the sleep screen
    /// Grimoire draws while it sleeps, and the Sleep after timer asks it to. Without it the Sleep
    /// settings page has only "Keep the screen on while Grimoire is open", the sleep screen is the
    /// page whatever settings.ini says, and the timer asks nothing.
    pub sleep: bool,
    /// Settings > Link to Napture (2.4) and its rows: the share server and discovery kept up for a
    /// paired computer. A platform whose shell does not keep Grimoire's network alive in the
    /// background (no multicast lock, say) says no, and the rows are left out.
    pub link: bool,
}

impl Services {
    pub const ALL: Services =
        Services { wifi: true, pairing: true, updates: true, koreader: true, calibration: true, sleep: true, link: true };

    /// ALL but the ones named in `off`: a list of the fields' names with commas between them
    /// ("wifi,updates"); a name that is none of them is passed over.
    pub fn without(off: &str) -> Services {
        let mut s = Services::ALL;
        for name in off.split(',') {
            match name.trim() {
                "wifi" => s.wifi = false,
                "pairing" => s.pairing = false,
                "updates" => s.updates = false,
                "koreader" => s.koreader = false,
                "calibration" => s.calibration = false,
                "sleep" => s.sleep = false,
                "link" => s.link = false,
                _ => {}
            }
        }
        s
    }
}

#[inline]
pub fn light_available() -> bool {
    active().light_available()
}
/// Asks the power service for the levels (blocks: two lipc runs, 95-191 ms on the Scribe 2). Once, at
/// the start, before the pens are opened; light_get asks again only while the brightness is unknown.
#[inline]
pub fn light_refresh() {
    active().light_refresh()
;
    let (mut intensity, mut warmth) = (-1, -1);
    active().light_get(&mut intensity, &mut warmth);
    LIGHT_CACHE.set((intensity, warmth, active().light_auto()));
}
/// Current levels (0..LIGHT_MAX) as last read or set; -1 where unknown.
#[inline]
pub fn light_get(intensity: &mut i32, warmth: &mut i32) {
    active().light_get(intensity, warmth)
;
    LIGHT_CACHE.set((*intensity, *warmth, LIGHT_CACHE.get().2));
}
/// The last known light levels, or (-1, -1) until a read or set has supplied them. This never
/// performs a platform call, so it is safe for shortcut and gesture dispatch.
#[inline]
pub fn light_cached() -> (i32, i32) {
    let (intensity, warmth, _) = LIGHT_CACHE.get();
    (intensity, warmth)
}
/// Unit tests: the levels `light_cached` answers on this thread, as a read would leave them (a warmth
/// of -1 with a level read: a light without warmth, which no set can leave).
#[cfg(test)]
pub fn test_light_cached(intensity: i32, warmth: i32) {
    LIGHT_CACHE.set((intensity, warmth, LIGHT_CACHE.get().2));
}
#[inline]
pub fn light_set_intensity(level: i32) {
    active().light_set_intensity(level)
;
    let (_, warmth, auto) = LIGHT_CACHE.get();
    LIGHT_CACHE.set((level.clamp(0, LIGHT_MAX), warmth, auto));
}
#[inline]
pub fn light_set_warmth(level: i32) {
    active().light_set_warmth(level)
;
    let (intensity, _, auto) = LIGHT_CACHE.get();
    LIGHT_CACHE.set((intensity, level.clamp(0, LIGHT_MAX), auto));
}
/// Whether the Kindle follows the room's light itself (com.lab126.powerd flAuto): 1 on, 0 off, -1
/// where this Kindle has no ambient-light sensor (or the power service does not say). Read once at
/// light_refresh, and set by light_set_auto: it never asks the power service.
#[inline]
pub fn light_auto() -> i32 {
    let cached = LIGHT_CACHE.get().2;
    if cached >= 0 {
        cached
    } else {
        active().light_auto()
    }
}
/// Turn the Kindle's own auto brightness on or off. Nothing happens where light_auto is -1 (no
/// sensor to follow). On the Kindle the write is waited for, so a light_get right after it reads
/// the level auto has picked.
#[inline]
pub fn light_set_auto(on: bool) {
    if light_auto() < 0 {
        return;
    }
    active().light_set_auto(on)
;
    let (intensity, warmth, _) = LIGHT_CACHE.get();
    LIGHT_CACHE.set((intensity, warmth, if on { 1 } else { 0 }));
}
/// The warmth as last read (light_get) or set, without asking the power service: -1 before either,
/// or on a Kindle without warm light.
#[inline]
pub fn light_warmth() -> i32 {
    let cached = LIGHT_CACHE.get().1;
    if cached >= 0 {
        cached
    } else {
        active().light_warmth()
}
}

/// Other bits of the Kindle system Grimoire drives.
/// Ask the power service to go to sleep, exactly as a power button press would. It turns
/// preventScreenSaver off first, in the same shell (the button is ignored while it is on), so a
/// "Sleep after: never" policy has to be applied again afterwards.
#[inline]
pub fn sys_request_sleep() {
    active().sys_request_sleep()
}
/// The power service's state, best effort (`lipc-get-prop -s com.lab126.powerd state`): 0 with e.g.
/// active, screenSaver, readyToSuspend or suspended in `out`, or -1 if it cannot be read. Blocks
/// (lipc can take half a second; at most about 1.5 s): only for the rare sleep and wake fallbacks,
/// never on the drawing path.
#[inline]
pub fn sys_powerd_state(out: &mut String, cap: usize) -> i32 {
    active().sys_powerd_state(out, cap)
}
/// Resume / pause the Kindle's window manager (only if the launcher paused it): the Kindle's own
/// screensaver can only show while it runs.
#[inline]
pub fn sys_kindle_ui(run: bool) -> bool {
    active().sys_kindle_ui(run)
}
/// Keep the power service from sleeping on its own (only for "Sleep after: never").
#[inline]
pub fn sys_prevent_sleep(prevent: bool) {
    active().sys_prevent_sleep(prevent)
}
/// Tell the power service the user is active (Grimoire grabs the pen and touch, so it cannot see).
#[inline]
pub fn sys_activity() {
    active().sys_activity()
}
/// The battery for the clock and battery corner (status.rs): its percent (-1 when unknown) and
/// whether it charges. On the Kindle: the kernel's power supply class, else the power service
/// (`lipc-get-prop com.lab126.powerd battLevel`, `isCharging`), asked at most once a minute by a
/// shell in the background: nothing waits for it, and a call answers what the last reading that
/// ended said (unknown before the first). Never on the drawing path or while the pen is near
/// (status.rs asks only when it may refresh). The simulator answers what the script's `battery`
/// command set.
#[inline]
pub fn sys_battery() -> Battery {
    active().sys_battery()
}
/// Ends a battery reading under way in the background, without waiting (or stops one that took
/// too long), whether or not the corner asks for the battery now: status_tick calls it each tick
/// awake, so a reading started before the corner went off or was held back is not left running
/// (one started just before a sleep ends at the first tick after the wake). Nothing
/// to do where readings do not run in the background.
#[inline]
pub fn sys_battery_reap() {
    active().sys_battery_reap()
}
/// What the platform's own system last said of the battery and the radios (Platform::sys_status), for
/// the status bar where the core cannot read them itself. Never waits.
#[inline]
pub fn sys_status() -> crate::status::SystemStatus {
    #[cfg(test)]
    if let Some(s) = TEST_STATUS.get() {
        return s;
    }
    active().sys_status()
}

#[cfg(test)]
thread_local! {
    /// A unit test's answer in place of the platform's, on that test's thread alone (`test_status`).
    static TEST_STATUS: Cell<Option<crate::status::SystemStatus>> = const { Cell::new(None) };
}

/// Unit tests: `sys_status` answers `s` on this thread until it is called again with None (the
/// platform's answer again), as `test_services` does for `sys_services`.
#[cfg(test)]
pub fn test_status(s: Option<crate::status::SystemStatus>) {
    TEST_STATUS.set(s);
}
/// The wall clock, unix seconds: what the corner shows (the simulator's script can set it).
#[inline]
pub fn sys_wall_clock() -> i64 {
    #[cfg(test)]
    if let Some(t) = TEST_WALL_CLOCK.get() {
        return t;
    }
    active().sys_wall_clock()
}

#[cfg(test)]
thread_local! {
    /// A unit test's clock in place of the platform's, on that test's thread alone (`test_wall_clock`).
    static TEST_WALL_CLOCK: Cell<Option<i64>> = const { Cell::new(None) };
}

/// Unit tests: `sys_wall_clock` answers `t` on this thread until it is called again with None (the
/// platform's clock again), as a script's `clock` line holds the simulator's: for a test that
/// compares drawn status bars, which show the minute (#371).
#[cfg(test)]
pub fn test_wall_clock(t: Option<i64>) {
    TEST_WALL_CLOCK.set(t);
}
/// Which of the device's services Grimoire looks after itself here (`Services`).
#[inline]
pub fn sys_services() -> Services {
    #[cfg(test)]
    if let Some(s) = TEST_SERVICES.get() {
        return s;
    }
    active().sys_services()
}

#[cfg(test)]
thread_local! {
    /// A unit test's answer in place of the platform's, on that test's thread alone (`test_services`).
    static TEST_SERVICES: Cell<Option<Services>> = const { Cell::new(None) };
}

/// Unit tests: `sys_services` answers `s` on this thread until it is called again with None (the
/// platform's answer again). Tests run side by side, so an environment variable would reach the others.
#[cfg(test)]
pub fn test_services(s: Option<Services>) {
    TEST_SERVICES.set(s);
}
/// Where this platform's builds are announced (`ReleaseFeed`, update.rs), for a system without an
/// updater Grimoire drives; None on the Kindle.
#[inline]
pub fn sys_release_feed() -> Option<crate::update::ReleaseFeed> {
    #[cfg(test)]
    if let Some(f) = TEST_RELEASE_FEED.get() {
        return f;
    }
    active().sys_release_feed()
}

#[cfg(test)]
thread_local! {
    /// A unit test's feed in place of the platform's, on that test's thread alone (`test_release_feed`).
    static TEST_RELEASE_FEED: Cell<Option<Option<crate::update::ReleaseFeed>>> = const { Cell::new(None) };
}

/// Unit tests: `sys_release_feed` answers `f` on this thread until it is called again with None (the
/// platform's answer again), as `test_services` does for `sys_services`.
#[cfg(test)]
pub fn test_release_feed(f: Option<Option<crate::update::ReleaseFeed>>) {
    TEST_RELEASE_FEED.set(f);
}

/// Whether the system can open an address for Grimoire (a browser): `sys_open_link`.
#[inline]
pub fn sys_opens_links() -> bool {
    active().sys_opens_links()
}

/// Hands an https address to the system to open (a browser), without waiting; false when it could not.
#[inline]
pub fn sys_open_link(url: &str) -> bool {
    active().sys_open_link(url)
}

/// What the device is called in Grimoire's text: "Kindle" on the Kindle, as the English and every
/// translation say. Another name is put in its place wherever a text is looked up (i18n.rs, the
/// device's name).
#[inline]
pub fn sys_device_name() -> &'static str {
    active().sys_device_name()
}
